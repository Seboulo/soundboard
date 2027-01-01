# Installe VB-Cable (et Hi-Fi Cable, comme faux casque et faux micro) sans fenêtre.
$ErrorActionPreference = 'Continue'
Set-Service Audiosrv -StartupType Automatic; Start-Service AudioEndpointBuilder, Audiosrv
$dir = Join-Path $env:RUNNER_TEMP 'cables'; New-Item -ItemType Directory -Force $dir | Out-Null
function Install-Cable($url, $pattern) {
  $name = [IO.Path]::GetFileNameWithoutExtension($url)
  Invoke-WebRequest $url -OutFile "$dir\$name.zip"
  Expand-Archive "$dir\$name.zip" "$dir\$name" -Force
  Get-ChildItem "$dir\$name" -Recurse -Include *.cat, *.sys | ForEach-Object {
    $c = (Get-AuthenticodeSignature $_.FullName).SignerCertificate
    if ($c) { $s = New-Object Security.Cryptography.X509Certificates.X509Store 'TrustedPublisher', 'LocalMachine'; $s.Open('ReadWrite'); $s.Add($c); $s.Close() }
  }
  $setup = Get-ChildItem "$dir\$name" -Recurse -Filter $pattern | Select-Object -First 1
  Write-Host "installe $($setup.FullName)"
  $p = Start-Process $setup.FullName '-i -h' -WorkingDirectory $setup.DirectoryName -PassThru
  if (-not $p.WaitForExit(120000)) { Write-Host 'trop long, arrêté'; $p.Kill() }
}
Install-Cable 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip' 'VBCABLE_Setup_x64.exe'
Install-Cable 'https://download.vb-audio.com/Download_CABLE/HiFiCableAsioBridgeSetup_v1007.zip' '*Setup*.exe'
Start-Sleep 5
Restart-Service Audiosrv -Force
Start-Sleep 5
Get-CimInstance Win32_PnPEntity -Filter "PNPClass='AudioEndpoint'" | ForEach-Object { Write-Host "  $($_.Name)" }
