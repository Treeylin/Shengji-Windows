@echo off
setlocal
set "NODE=C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\node\bin\node.exe"
set "PNPM=C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\pnpm\bin\pnpm.mjs"
"%NODE%" "%PNPM%" %*

