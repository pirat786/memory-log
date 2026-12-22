param(
    [double]$Minutes = 10,
    [string]$Corpus = ''
)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if (-not (Test-Path '.venv-train/Scripts/python.exe')) {
        uv venv --python 3.12 .venv-train
        if ($LASTEXITCODE -ne 0) { throw 'Failed to create .venv-train' }
        uv pip install --python .venv-train/Scripts/python.exe torch --index-url https://download.pytorch.org/whl/cu126
        if ($LASTEXITCODE -ne 0) { throw 'Failed to install CUDA PyTorch' }
        uv pip install --python .venv-train/Scripts/python.exe onnx onnxruntime onnxscript zstandard
        if ($LASTEXITCODE -ne 0) { throw 'Failed to install onnx/onnxruntime/zstandard' }
    }
    $pyArgs = @('-u', 'tools/train_neural.py', '--minutes', $Minutes)
    if ($Corpus -ne '') {
        $pyArgs += @('--corpus', $Corpus)
    }
    & .venv-train/Scripts/python.exe @pyArgs
    if ($LASTEXITCODE -ne 0) { throw 'Neural training failed' }
} finally {
    Pop-Location
}
