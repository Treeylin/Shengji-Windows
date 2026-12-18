$env:RUSTUP_HOME = 'D:\tools\rust\rustup'
$env:CARGO_HOME = 'D:\tools\rust\cargo'
$env:PATH = 'D:\tools\rust\cargo\bin;D:\tools\mingw64\bin;C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\node\bin;' + $env:PATH
$env:SJ_NODE = 'C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\node\bin\node.exe'
$env:SJ_PNPM = 'C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\pnpm\bin\pnpm.mjs'
function sj-pnpm { & $env:SJ_NODE $env:SJ_PNPM @args }

