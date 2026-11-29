use std::{
    io::{self, Read, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};

use crate::{Queued, Run, Runs};

pub fn chi_recipe(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err("usage: chi-recipe <name>".to_owned());
    };
    let socket =
        std::env::var_os("CHI_RECIPE_SOCKET").unwrap_or_else(|| agents::RECIPE_SOCKET.into());
    let mut stream = std::os::unix::net::UnixStream::connect(&socket)
        .map_err(|e| format!("chi-recipe works only inside a chi routine: {e}"))?;
    stream
        .write_all(format!("{name}\n").as_bytes())
        .map_err(|e| format!("chi-recipe: {e}"))?;
    frames(stream, io::stdout().lock()).map_err(|e| format!("chi-recipe: {e}"))
}

fn frames(mut stream: impl Read, mut out: impl Write) -> io::Result<u8> {
    loop {
        let mut len = [0; 4];
        stream.read_exact(&mut len)?;
        let mut chunk = vec![0; u32::from_be_bytes(len) as usize];
        stream.read_exact(&mut chunk)?;
        if chunk.is_empty() {
            let mut status = [0];
            stream.read_exact(&mut status)?;
            return Ok(status[0]);
        }
        out.write_all(&chunk)?;
        out.flush()?;
    }
}

async fn chunk(out: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    out.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    out.write_all(bytes).await
}

async fn end(out: &mut (impl AsyncWrite + Unpin), status: u8) -> io::Result<()> {
    chunk(out, &[]).await?;
    out.write_all(&[status]).await
}

async fn forward(out: &mut (impl AsyncWrite + Unpin), log: &Path, from: u64) -> io::Result<u64> {
    let Ok(mut file) = tokio::fs::File::open(log).await else {
        return Ok(0);
    };
    file.seek(SeekFrom::Start(from)).await?;
    let mut new = Vec::new();
    file.read_to_end(&mut new).await?;
    if !new.is_empty() {
        chunk(out, &new).await?;
    }
    Ok(new.len() as u64)
}

async fn relay(
    out: &mut (impl AsyncWrite + Unpin),
    log: &Path,
    done: impl Future<Output = bool>,
) -> io::Result<()> {
    tokio::pin!(done);
    let mut sent = 0;
    loop {
        let finished = tokio::time::timeout(Duration::from_secs(1), done.as_mut())
            .await
            .ok();
        sent += forward(out, log, sent).await?;
        if let Some(ok) = finished {
            return end(out, u8::from(!ok)).await;
        }
    }
}

pub(crate) fn listen(bin: &Path, socket: &Path) -> Result<UnixListener, String> {
    let io = |e: io::Error| format!("the chi-recipe socket: {e}");
    std::fs::create_dir_all(bin).map_err(io)?;
    std::os::unix::fs::symlink(std::env::current_exe().map_err(io)?, bin.join("chi-recipe"))
        .map_err(io)?;
    UnixListener::bind(socket).map_err(io)
}

impl Runs {
    pub(crate) async fn serve_recipes(
        self,
        listener: UnixListener,
        run: Run,
        work: PathBuf,
        allowed: Vec<String>,
    ) {
        while let Ok((stream, _)) = listener.accept().await {
            let (runs, run, work, allowed) =
                (self.clone(), run.clone(), work.clone(), allowed.clone());
            tokio::spawn(async move {
                let _ = runs.answer(stream, &run, &work, &allowed).await;
            });
        }
    }

    async fn answer(
        &self,
        stream: UnixStream,
        run: &Run,
        work: &Path,
        allowed: &[String],
    ) -> io::Result<()> {
        let (read, mut write) = stream.into_split();
        let mut name = String::new();
        tokio::io::BufReader::new(read.take(128))
            .read_line(&mut name)
            .await?;
        match self.dispatch(run, work, allowed, name.trim()).await {
            Ok(id) => {
                let done = async { self.wait(id).await.is_ok_and(|run| run.status == "done") };
                relay(&mut write, &self.log(id), done).await
            }
            Err(message) => {
                chunk(&mut write, format!("{message}\n").as_bytes()).await?;
                end(&mut write, 2).await
            }
        }
    }

    async fn dispatch(
        &self,
        run: &Run,
        work: &Path,
        allowed: &[String],
        name: &str,
    ) -> Result<i64, String> {
        if !allowed.iter().any(|recipe| recipe == name) {
            return Err(format!(
                "chi-recipe: routine {} may run only these recipes: {}",
                run.name,
                allowed.join(", ")
            ));
        }
        let (repo, _) = self.source_repo(run).await?;
        let queued = Queued {
            kind: "recipe".to_owned(),
            name: name.to_owned(),
            commit: run.commit.clone(),
            branch: run.branch.clone(),
            trigger: format!("routine #{}", run.id),
            source: work.display().to_string(),
            ..Queued::default()
        };
        self.insert(&repo, queued).await.map_err(|f| f.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn client(stream: UnixStream) -> (u8, String) {
        let stream = stream.into_std().unwrap();
        stream.set_nonblocking(false).unwrap();
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            let status = frames(stream, &mut out).unwrap();
            (status, String::from_utf8(out).unwrap())
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn chi_recipe_prints_the_streamed_log_and_exits_with_the_recipe_status() {
        let log = std::env::temp_dir().join(format!("chi-recipe-{}.log", shell::secret()));
        let (mut server, near) = UnixStream::pair().unwrap();
        let writer = log.clone();
        let done = async move {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            std::fs::write(&writer, "building\n").unwrap();
            tokio::time::sleep(Duration::from_millis(1200)).await;
            std::fs::write(&writer, "building\nfailed\n").unwrap();
            false
        };
        let (relayed, answer) = tokio::join!(relay(&mut server, &log, done), client(near));
        relayed.unwrap();
        assert_eq!(answer, (1, "building\nfailed\n".to_owned()));

        let (mut server, near) = UnixStream::pair().unwrap();
        let refused = async {
            chunk(&mut server, b"not allowed\n").await.unwrap();
            end(&mut server, 2).await.unwrap();
        };
        let ((), answer) = tokio::join!(refused, client(near));
        assert_eq!(answer, (2, "not allowed\n".to_owned()));
        let _ = std::fs::remove_file(&log);
    }
}
