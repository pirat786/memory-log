param(
    [double]$Minutes = 5,
    [string]$Corpus = 'tools/checkpoints/ru_modern_corpus.txt'
)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    & .venv-train/Scripts/python.exe -u tools/train_rubert.py --minutes $Minutes --corpus $Corpus
    if ($LASTEXITCODE -ne 0) { throw 'RuBERT context training failed' }
} finally {
    Pop-Location
}
