$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$publishRoot = Join-Path $projectRoot 'dist'
$frontendRoot = Join-Path $publishRoot 'frontend'

dotnet publish (Join-Path $projectRoot 'OMNI.Launcher\OMNI.Launcher.csproj') -c Release -o $publishRoot
New-Item -ItemType Directory -Force -Path $frontendRoot | Out-Null
Copy-Item (Join-Path $projectRoot '*.html') $frontendRoot -Force
Copy-Item (Join-Path $projectRoot '*.css') $frontendRoot -Force
Copy-Item (Join-Path $projectRoot '*.js') $frontendRoot -Force
Write-Host "Built: $publishRoot\OMNI.exe"
