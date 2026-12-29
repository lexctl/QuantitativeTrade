# Starts the server on this PC. Settings live in data\config.json and the
# access token in data\token.txt; the server creates each on its first run.
# The admin app (QuantitativeTradeAdmin.exe) edits both.
#
# For AI, edit data\config.json, or set these first (they win for one run):
#   $env:HC_AI_BASE_URL = "http://127.0.0.1:11434/v1"
#   $env:HC_AI_MODEL    = "<model name>"
#   $env:HC_AI_KEY      = "<key>"   # cloud models only

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$env:HC_DATA = Join-Path $root "data"
Set-Location $root
cargo run -p hc-server
