# source this before building: adds Rust and the MinGW C compiler to PATH
export PATH="$HOME/.cargo/bin:$(cygpath -u "$LOCALAPPDATA")/Microsoft/WinGet/Packages/BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe/mingw64/bin:$PATH"
export CARGO_TARGET_DIR="$(cygpath -u "$LOCALAPPDATA")/quicklog-target"
