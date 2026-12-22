param(
    [double]$Minutes = 5,
    [string]$Corpus = 'tools/checkpoints/ru_modern_corpus.txt',
    [ValidateRange(0, 2147483647)]
    [int]$Steps = 0
)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $options = @()
    if ($Steps -gt 0) { $options = @('--steps', $Steps) }
    & .venv-train/Scripts/python.exe -u tools/train_rubert.py --minutes $Minutes --corpus $Corpus @options
    if ($LASTEXITCODE -ne 0) { throw 'RuBERT context training failed' }
} finally {
    Pop-Location
}
