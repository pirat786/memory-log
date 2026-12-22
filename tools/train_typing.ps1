# Generate private synthetic samples, calibrate, then exercise the Windows Edit control.
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $model = (Resolve-Path 'app/keyboard-model/ru_confidence.bin').Path
    $previous = [IO.File]::ReadAllBytes($model)
    New-Item -ItemType Directory -Force -Path target | Out-Null
    rustc --edition 2021 -O tools/train_typing.rs -o target/train_typing.exe
    if ($LASTEXITCODE -ne 0) { throw 'Trainer compilation failed' }
    try {
        & ./target/train_typing.exe
        if ($LASTEXITCODE -ne 0) { throw 'Model validation failed' }
        cargo test -p memory-log 'typing::' -- --nocapture
        if ($LASTEXITCODE -ne 0) { throw 'Typing regression tests failed' }
    } catch {
        [IO.File]::WriteAllBytes($model, $previous)
        throw
    }
    Write-Output 'Model verified. Rebuild the desktop app to embed changed weights.'
} finally {
    Pop-Location
}
