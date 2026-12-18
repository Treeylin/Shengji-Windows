@echo off
setlocal
set "RUSTUP_HOME=D:\tools\rust\rustup"
set "CARGO_HOME=D:\tools\rust\cargo"
set "PATH=D:\tools\rust\cargo\bin;D:\tools\mingw64\bin;%PATH%"
call "C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\node\bin\node.exe" "D:\tools\tauri-cli-npm\node_modules\@tauri-apps\cli\tauri.js" %*
