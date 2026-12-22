# Generate private synthetic samples, calibrate ru_model.mlm, then run typing tests.
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $model = (Resolve-Path 'app/keyboard-model/ru_model.mlm').Path
    $previous = [IO.File]::ReadAllBytes($model)
    try {
        cargo run --release --manifest-path app/Cargo.toml --example train_typing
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
