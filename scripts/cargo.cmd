@echo off
setlocal
set "RUSTUP_HOME=D:\tools\rust\rustup"
set "CARGO_HOME=D:\tools\rust\cargo"
set "PATH=D:\tools\rust\cargo\bin;D:\tools\mingw64\bin;%PATH%"
call "D:\tools\rust\cargo\bin\cargo.exe" %*

