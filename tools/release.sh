#!/usr/bin/env bash
# Builds both apps and everything a GitHub release needs into dist/. Uploads nothing.
# Keys: ~/.tauri/audio-translator.key (Windows updates) and ~/.tauri/audio-translator-android.properties (APK).
# Android: JAVA_HOME and ANDROID_HOME have to be set; GRADLE may name the gradle to use.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/src-tauri/Cargo.toml | head -1)
base="https://github.com/Pion2eer/audio-translator/releases/download/v$version"
rm -rf dist && mkdir dist

export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/audio-translator.key)" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
(cd desktop && npx tauri build)
setup="target/release/bundle/nsis/Audio Translator_${version}_x64-setup.exe"
cp "$setup" "dist/AudioTranslator-$version-setup.exe"

(cd android && "${GRADLE:-./gradlew}" --console=plain lintRelease assembleRelease)
apk="dist/AudioTranslator-$version.apk"
cp android/app/build/outputs/apk/release/app-release.apk "$apk"

now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
cat > dist/latest.json <<J
{"version": "$version", "pub_date": "$now", "notes": "", "platforms": {"windows-x86_64": {"signature": "$(cat "$setup.sig")", "url": "$base/AudioTranslator-$version-setup.exe"}}}
J
cat > dist/android.json <<J
{"version": "$version", "url": "$base/AudioTranslator-$version.apk", "sha256": "$(sha256sum "$apk" | cut -d' ' -f1)"}
J
ls -l dist
