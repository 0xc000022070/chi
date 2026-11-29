#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

sdk=${ANDROID_HOME:?set ANDROID_HOME}
tools=$(ls -d "$sdk"/build-tools/* | sort -V | tail -1)
platform=$(ls -d "$sdk"/platforms/* | sort -V | tail -1)/android.jar
keys=${CHI_KEYS:-$HOME/.config/chi}
url=${CHI_URL:?set CHI_URL to the chi url the app opens}
url=${url%/}
[[ $url =~ ^https?://[A-Za-z0-9.:-]+$ ]] || { echo "CHI_URL must be a bare http(s)://host[:port], not $url" >&2; exit 1; }
code=${CHI_COMMIT_COUNT:-$(git rev-list --count HEAD)}
commit=${CHI_COMMIT:-$(git rev-parse HEAD)}

rm -rf out && mkdir -p out/classes out/dex
"$tools/aapt2" compile --dir res -o out/res.zip
"$tools/aapt2" link -o out/unsigned.apk -I "$platform" --manifest AndroidManifest.xml --java out/gen \
    --version-code "$code" --version-name "${commit:0:7}" out/res.zip
printf 'package app.chi;\n\nfinal class Host {\n    static final String URL = "%s";\n}\n' "$url" > out/gen/app/chi/Host.java
javac -nowarn -source 17 -target 17 -cp "$platform" -d out/classes out/gen/app/chi/R.java out/gen/app/chi/Host.java src/app/chi/Main.java
java -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --release --min-api 33 --lib "$platform" --output out/dex out/classes/app/chi/*.class
(cd out/dex && zip -q ../unsigned.apk classes.dex)
"$tools/zipalign" -f 4 out/unsigned.apk out/aligned.apk

if [ ! -f "$keys/android.jks" ]; then
    mkdir -p "$keys"
    (umask 077 && openssl rand -hex 24 > "$keys/android.pass")
    keytool -genkeypair -keystore "$keys/android.jks" -storepass:file "$keys/android.pass" \
        -alias chi -keyalg EC -validity 36500 -dname CN=chi
    chmod 600 "$keys/android.jks"
fi
java -jar "$tools/lib/apksigner.jar" sign --ks "$keys/android.jks" --ks-pass "file:$keys/android.pass" --out out/chi.apk out/aligned.apk
ls -l out/chi.apk

if [ "${1:-}" = publish ]; then
    CHI_TOKEN=$(cat "$keys/token-chi") chi push --url "$url" --version "$code" \
        --commit "$commit" --branch "$(git branch --show-current)" --tag release out/chi.apk
fi
