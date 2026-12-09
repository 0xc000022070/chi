use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::{Path as FsPath, PathBuf},
    time::{Duration, SystemTime},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use shell::Failure;
use sourcemap::DecodedMap;

use crate::Bugs;

const CHUNK_SIZE: usize = 8 * 1024 * 1024;
const MAX_BUNDLE: usize = 256 * 1024 * 1024;
const MAX_MAP: u64 = 128 * 1024 * 1024;
const MAX_MAPS_PER_BUNDLE: usize = 16;
const CHUNK_TTL: Duration = Duration::from_secs(86_400);

pub fn routes() -> Router<Bugs> {
    Router::new()
        .route(
            "/api/0/organizations/{org}/chunk-upload/",
            get(options)
                .post(chunks)
                .layer(DefaultBodyLimit::max(CHUNK_SIZE + 1024 * 1024)),
        )
        .route(
            "/api/0/organizations/{org}/artifactbundle/assemble/",
            post(assemble),
        )
}

fn chunk_dir(data: &FsPath) -> PathBuf {
    data.join("sourcemaps").join("chunks")
}

fn map_path(data: &FsPath, project_id: i64, debug_id: &str) -> PathBuf {
    data.join("sourcemaps")
        .join(project_id.to_string())
        .join(format!("{debug_id}.map"))
}

fn sha1_hex(data: &[u8]) -> String {
    shell::hex(&Sha1::digest(data))
}

fn is_sha1(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn debug_id(s: &str) -> Option<String> {
    let id = s.trim().to_ascii_lowercase();
    let ok =
        (32..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    ok.then_some(id)
}

async fn uploader(bugs: &Bugs, headers: &HeaderMap, org: &str) -> Result<i64, Failure> {
    let unauthorized = || Failure::new(StatusCode::UNAUTHORIZED, "unknown upload token");
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(unauthorized)?;
    let repo = bugs
        .shell
        .repo_by_token(token.trim())
        .await?
        .ok_or_else(unauthorized)?;
    match bugs.shell.org_address(repo.org_id).await? {
        Some((slug, _)) if slug == org => Ok(repo.org_id),
        _ => Err(Failure::forbidden()),
    }
}

async fn options(
    State(bugs): State<Bugs>,
    Path(org): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, Failure> {
    uploader(&bugs, &headers, &org).await?;
    Ok(Json(json!({
        "url": format!("/api/0/organizations/{org}/chunk-upload/"),
        "chunkSize": CHUNK_SIZE,
        "chunksPerRequest": 1,
        "maxFileSize": MAX_BUNDLE,
        "maxRequestSize": CHUNK_SIZE + 512 * 1024,
        "concurrency": 2,
        "hashAlgorithm": "sha1",
        "compression": ["gzip"],
        "accept": ["artifact_bundles"],
    })))
}

async fn chunks(
    State(bugs): State<Bugs>,
    Path(org): Path<String>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<StatusCode, Failure> {
    uploader(&bugs, &headers, &org).await?;
    let dir = chunk_dir(&bugs.data);
    tokio::fs::create_dir_all(&dir).await?;
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|_| Failure::bad_request("bad multipart body"))?
    {
        let gzipped = match field.name() {
            Some("file") => false,
            Some("file_gzip") => true,
            _ => continue,
        };
        let claimed = field.file_name().unwrap_or("").to_ascii_lowercase();
        let bytes = field
            .bytes()
            .await
            .map_err(|_| Failure::bad_request("bad multipart body"))?;
        let chunk = if gzipped {
            let mut out = Vec::new();
            GzDecoder::new(&bytes[..])
                .take(CHUNK_SIZE as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|_| Failure::bad_request("bad gzip chunk"))?;
            out
        } else {
            bytes.to_vec()
        };
        if chunk.len() > CHUNK_SIZE || !is_sha1(&claimed) || sha1_hex(&chunk) != claimed {
            return Err(Failure::bad_request("chunk does not match its checksum"));
        }
        let partial = dir.join(format!("{claimed}.part"));
        tokio::fs::write(&partial, &chunk).await?;
        tokio::fs::rename(&partial, dir.join(&claimed)).await?;
    }
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
struct Assemble {
    checksum: String,
    chunks: Vec<String>,
    #[serde(default)]
    projects: Vec<String>,
}

async fn assemble(
    State(bugs): State<Bugs>,
    Path(org): Path<String>,
    headers: HeaderMap,
    Json(request): Json<Assemble>,
) -> Result<Json<Value>, Failure> {
    let org_id = uploader(&bugs, &headers, &org).await?;
    let checksum = request.checksum.to_ascii_lowercase();
    if !is_sha1(&checksum)
        || !request.chunks.iter().all(|c| is_sha1(c))
        || request.chunks.len() > MAX_BUNDLE / CHUNK_SIZE + 1
    {
        return Err(Failure::bad_request("bad checksum"));
    }
    let projects = project_ids(&bugs, org_id, request.projects).await?;
    if projects.is_empty() {
        return Ok(Json(
            json!({ "state": "error", "missingChunks": [], "detail": "no such project in this org" }),
        ));
    }

    let dir = chunk_dir(&bugs.data);
    // sentry-cli polls assemble again after it succeeds, when the chunks are already gone.
    let ids: Vec<String> = projects.iter().map(i64::to_string).collect();
    let done = dir.join(format!("{checksum}-{}.ok", ids.join("-")));
    if tokio::fs::try_exists(&done).await? {
        return Ok(Json(json!({ "state": "ok", "missingChunks": [] })));
    }
    let chunks: Vec<PathBuf> = request
        .chunks
        .iter()
        .map(|c| dir.join(c.to_ascii_lowercase()))
        .collect();
    let mut missing = Vec::new();
    for (name, path) in request.chunks.iter().zip(&chunks) {
        if !tokio::fs::try_exists(path).await? {
            missing.push(name.clone());
        }
    }
    if !missing.is_empty() {
        return Ok(Json(
            json!({ "state": "not_found", "missingChunks": missing }),
        ));
    }

    let data = bugs.data.clone();
    let stored =
        tokio::task::spawn_blocking(move || store(&data, &chunks, &checksum, &projects, &done))
            .await
            .map_err(|_| Failure::new(StatusCode::INTERNAL_SERVER_ERROR, "assemble panicked"))?;

    Ok(Json(match stored {
        Ok(()) => json!({ "state": "ok", "missingChunks": [] }),
        Err(detail) => json!({ "state": "error", "missingChunks": [], "detail": detail }),
    }))
}

async fn project_ids(bugs: &Bugs, org_id: i64, names: Vec<String>) -> Result<Vec<i64>, Failure> {
    bugs.db
        .call(move |conn| {
            let mut find =
                conn.prepare("SELECT id FROM projects WHERE org_id = ?1 AND name = ?2")?;
            names
                .iter()
                .filter_map(|name| find.query_row((org_id, name), |row| row.get(0)).ok())
                .map(Ok)
                .collect()
        })
        .await
}

fn store(
    data: &FsPath,
    chunks: &[PathBuf],
    checksum: &str,
    projects: &[i64],
    done: &FsPath,
) -> Result<(), String> {
    let mut bundle = Vec::new();
    for path in chunks {
        bundle.extend(std::fs::read(path).map_err(|e| e.to_string())?);
        if bundle.len() > MAX_BUNDLE {
            return Err("bundle too large".to_owned());
        }
    }
    if sha1_hex(&bundle) != checksum {
        return Err("bundle does not match its checksum".to_owned());
    }
    let maps = extract(&bundle)?;
    for project_id in projects {
        for (id, map) in &maps {
            let path = map_path(data, *project_id, id);
            std::fs::create_dir_all(path.parent().expect("a map path has a parent"))
                .map_err(|e| e.to_string())?;
            std::fs::write(&path, map).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(done, b"").map_err(|e| e.to_string())?;
    chunks
        .iter()
        .for_each(|path| drop(std::fs::remove_file(path)));
    Ok(())
}

fn extract(bundle: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bundle))
        .map_err(|e| format!("bad artifact bundle: {e}"))?;
    let read =
        |archive: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str| -> Result<Vec<u8>, String> {
            let mut out = Vec::new();
            let entry = archive.by_name(name).map_err(|e| format!("{name}: {e}"))?;
            entry
                .take(MAX_MAP + 1)
                .read_to_end(&mut out)
                .map_err(|e| format!("{name}: {e}"))?;
            if out.len() as u64 > MAX_MAP {
                return Err(format!("{name}: too large"));
            }
            Ok(out)
        };
    let manifest: Value = serde_json::from_slice(&read(&mut archive, "manifest.json")?)
        .map_err(|e| format!("manifest.json: {e}"))?;
    let mut maps = Vec::new();
    for (name, file) in manifest["files"].as_object().into_iter().flatten() {
        if file["type"] != "source_map" {
            continue;
        }
        if maps.len() == MAX_MAPS_PER_BUNDLE {
            return Err(format!("more than {MAX_MAPS_PER_BUNDLE} source maps"));
        }
        let mut map: Value = serde_json::from_slice(&read(&mut archive, name)?)
            .map_err(|e| format!("{name}: {e}"))?;
        let header = file["headers"]["debug-id"]
            .as_str()
            .or(file["headers"]["debug_id"].as_str());
        let Some(id) = header
            .or(map["debugId"].as_str())
            .or(map["debug_id"].as_str())
            .and_then(debug_id)
        else {
            continue;
        };
        slim(&mut map);
        maps.push((id, serde_json::to_vec(&map).map_err(|e| e.to_string())?));
    }
    Ok(maps)
}

/// EAS builds in a fresh absolute directory each time; stripping it keeps one crash one issue
/// across builds.
fn slim(map: &mut Value) {
    if let Some(object) = map.as_object_mut() {
        object.remove("sourcesContent");
    }
    let Some(sources) = map["sources"].as_array_mut() else {
        return;
    };
    let root = sources
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| s.starts_with('/'))
        .find_map(|s| s.find("/node_modules/").map(|i| s[..=i].to_owned()));
    let Some(root) = root else { return };
    for source in sources.iter_mut() {
        if let Some(relative) = source.as_str().and_then(|s| s.strip_prefix(root.as_str())) {
            *source = Value::String(relative.to_owned());
        }
    }
}

pub struct Symbolicator {
    data: PathBuf,
    last: Option<(PathBuf, DecodedMap)>,
}

impl Symbolicator {
    pub fn new(data: &FsPath) -> Self {
        Self {
            data: data.to_owned(),
            last: None,
        }
    }
    fn map(&mut self, project_id: i64, id: &str) -> Option<&DecodedMap> {
        let path = map_path(&self.data, project_id, id);
        if self.last.as_ref().is_none_or(|(held, _)| *held != path) {
            let map = sourcemap::decode_slice(&std::fs::read(&path).ok()?).ok()?;
            drop(
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .and_then(|f| f.set_modified(SystemTime::now())),
            );
            self.last = Some((path, map));
        }
        self.last.as_ref().map(|(_, map)| map)
    }

    pub fn apply(&mut self, project_id: i64, event: &mut Value) {
        let images: HashMap<String, String> = event["debug_meta"]["images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|image| image["type"] == "sourcemap")
            .filter_map(|image| {
                Some((
                    image["code_file"].as_str()?.to_owned(),
                    debug_id(image["debug_id"].as_str()?)?,
                ))
            })
            .collect();
        if images.is_empty() {
            return;
        }
        let Some(values) = event["exception"]["values"].as_array_mut() else {
            return;
        };
        for frame in values.iter_mut().flat_map(|v| {
            v["stacktrace"]["frames"]
                .as_array_mut()
                .into_iter()
                .flatten()
        }) {
            let file = frame["abs_path"]
                .as_str()
                .or(frame["filename"].as_str())
                .unwrap_or("");
            let Some(id) = images.get(file) else { continue };
            let (Some(line), Some(col)) = (frame["lineno"].as_u64(), frame["colno"].as_u64())
            else {
                continue;
            };
            let (line, col) = (line.saturating_sub(1) as u32, col.saturating_sub(1) as u32);
            let Some(map) = self.map(project_id, id) else {
                continue;
            };
            let Some(token) = map.lookup_token(line, col) else {
                continue;
            };
            let Some(source) = token.get_source() else {
                continue;
            };
            let function = match map {
                DecodedMap::Hermes(hermes) => hermes.get_original_function_name(col),
                _ => None,
            };
            if let Some(function) =
                function.filter(|f| !matches!(*f, "" | "<anonymous>" | "<global>"))
            {
                frame["function"] = json!(function);
            }
            frame["in_app"] = json!(!source.contains("node_modules/"));
            frame["filename"] = json!(source);
            frame["abs_path"] = json!(source);
            frame["lineno"] = json!(token.get_src_line() + 1);
            frame["colno"] = json!(token.get_src_col() + 1);
        }
    }
}

pub fn prune(data: &FsPath, retention: Duration) {
    let root = data.join("sourcemaps");
    let Ok(dirs) = std::fs::read_dir(&root) else {
        return;
    };
    let now = SystemTime::now();
    for dir in dirs.flatten() {
        let ttl = if dir.file_name() == "chunks" {
            CHUNK_TTL
        } else {
            retention
        };
        for file in std::fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let age = file
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok());
            if age.is_some_and(|age| age > ttl) {
                drop(std::fs::remove_file(file.path()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_ids_cannot_name_other_files() {
        assert_eq!(
            debug_id("6F2A1B3C-0000-4000-8000-0123456789AB").as_deref(),
            Some("6f2a1b3c-0000-4000-8000-0123456789ab")
        );
        assert!(debug_id("../../etc/passwd").is_none());
        assert!(debug_id("").is_none());
    }

    #[test]
    fn slim_drops_sources_and_the_build_directory() {
        let mut map = json!({
            "sources": ["/b/123/build/src/app/a.tsx", "/b/123/build/node_modules/react/index.js", "__prelude__"],
            "sourcesContent": ["x", "y", "z"],
        });
        slim(&mut map);
        assert_eq!(
            map["sources"],
            json!([
                "src/app/a.tsx",
                "node_modules/react/index.js",
                "__prelude__"
            ])
        );
        assert!(map.get("sourcesContent").is_none());

        let nested = json!(["node_modules/@expo/x/node_modules/y/z.js", "src/a.ts"]);
        let mut relative = json!({ "sources": nested });
        slim(&mut relative);
        assert_eq!(relative["sources"], nested);
    }

    #[test]
    fn frames_take_the_original_position_from_the_uploaded_map() {
        let data = std::env::temp_dir().join(format!("bugs-symbols-{}", std::process::id()));
        let id = "6f2a1b3c-0000-4000-8000-0123456789ab";
        let path = map_path(&data, 2, id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let map = json!({"version": 3, "sources": ["src/a.ts", "node_modules/x/y.js"], "names": [], "mappings": "AAAA,UAAU,UCAA"});
        std::fs::write(&path, map.to_string()).unwrap();
        let frame = |col| json!({"filename": "app:///index.android.bundle", "lineno": 1, "colno": col, "function": "f", "in_app": true});
        let mut event = json!({
            "debug_meta": {"images": [{"type": "sourcemap", "code_file": "app:///index.android.bundle", "debug_id": id.to_uppercase()}]},
            "exception": {"values": [{"stacktrace": {"frames": [frame(12), frame(25), {"filename": "native", "lineno": 1, "colno": 1}]}}]},
        });
        let mut symbolicator = Symbolicator::new(&data);
        let mut early = event.clone();
        std::fs::rename(&path, data.join("held")).unwrap();
        symbolicator.apply(2, &mut early);
        assert_eq!(
            early["exception"]["values"][0]["stacktrace"]["frames"][0]["filename"],
            "app:///index.android.bundle"
        );
        std::fs::rename(data.join("held"), &path).unwrap();
        symbolicator.apply(2, &mut event);
        let frames = &event["exception"]["values"][0]["stacktrace"]["frames"];
        assert_eq!(frames[0]["filename"], "src/a.ts");
        assert_eq!(
            (frames[0]["lineno"].as_u64(), frames[0]["colno"].as_u64()),
            (Some(1), Some(11))
        );
        assert_eq!(frames[0]["in_app"], true);
        assert_eq!(frames[1]["filename"], "node_modules/x/y.js");
        assert_eq!(frames[1]["in_app"], false);
        assert_eq!(frames[2]["filename"], "native");

        let mut other_project = event.clone();
        other_project["exception"]["values"][0]["stacktrace"]["frames"][0] = frame(12);
        Symbolicator::new(&data).apply(3, &mut other_project);
        assert_eq!(
            other_project["exception"]["values"][0]["stacktrace"]["frames"][0]["filename"],
            "app:///index.android.bundle"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }
}
