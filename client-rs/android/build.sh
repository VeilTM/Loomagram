#!/bin/bash
# Сборка APK в Windows (Git Bash). Аргументы — архитектуры, по умолчанию arm64-v8a.
#   ./build.sh                     выпуск для телефонов
#   ./build.sh x86_64              для эмулятора
# В APK попадают только перечисленные архитектуры.
set -euo pipefail
cd "$(dirname "$0")"
SDK="$(cygpath -m "${ANDROID_HOME:-$LOCALAPPDATA/Android/Sdk}")"
NDK="$SDK/ndk/27.2.12479018"
BIN="$NDK/toolchains/llvm/prebuilt/windows-x86_64/bin"
export JAVA_HOME="${JAVA_HOME:-$(cygpath -m "$LOCALAPPDATA")/Programs/vibegram-jdk/jdk-21.0.13.1+2}"
export ANDROID_HOME="$SDK" ANDROID_NDK_ROOT="$NDK" ANDROID_NDK_HOME="$NDK"
export CMAKE_GENERATOR=Ninja

abis=("${@:-arm64-v8a}")
for abi in "${abis[@]}"; do
  case "$abi" in
    arm64-v8a) target=aarch64-linux-android ;;
    x86_64) target=x86_64-linux-android ;;
    *) echo "неизвестная архитектура: $abi"; exit 1 ;;
  esac
  lower=${target//-/_}
  upper=${lower^^}
  export "CC_$lower=$BIN/${target}26-clang.cmd" "CXX_$lower=$BIN/${target}26-clang++.cmd" "AR_$lower=$BIN/llvm-ar.exe"
  export "CARGO_TARGET_${upper}_LINKER=$BIN/${target}26-clang.cmd"
  # файл NDK берёт архитектуру только из переменных CMake, поэтому задаём их своим файлом
  toolchain="$(cygpath -m "$PWD/../target")/android-$abi.cmake"
  mkdir -p ../target
  printf 'set(ANDROID_ABI %s)\nset(ANDROID_PLATFORM android-26)\ninclude("%s")\n' "$abi" "$NDK/build/cmake/android.toolchain.cmake" > "$toolchain"
  export "CMAKE_TOOLCHAIN_FILE_$lower=$toolchain"
  (cd .. && cargo build --release --lib --target "$target")
  mkdir -p "app/src/main/jniLibs/$abi"
  cp "../target/$target/release/libloomagram_app.so" "app/src/main/jniLibs/$abi/"
  # если библиотеке нужна стандартная библиотека C++, кладём её рядом
  if "$BIN/llvm-readelf.exe" -d "app/src/main/jniLibs/$abi/libloomagram_app.so" | grep -q libc++_shared; then
    cp "$NDK/toolchains/llvm/prebuilt/windows-x86_64/sysroot/usr/lib/$target/libc++_shared.so" "app/src/main/jniLibs/$abi/"
  fi
done

echo "sdk.dir=$SDK" > local.properties
./gradlew.bat assembleRelease -q "-Pabis=$(IFS=,; echo "${abis[*]}")"
ls -l app/build/outputs/apk/release/app-release.apk
