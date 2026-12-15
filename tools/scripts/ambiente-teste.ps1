# Abre 3 copias do ArcaCast compilado, cada uma com perfil e dados proprios (Ana, Beto, Caio), para testar
# salas, mensagens e status num PC so. Nao toca no ArcaCast instalado nem nos contatos dele.
#   ambiente-teste.ps1            abre (ou reabre) as 3 janelas
#   ambiente-teste.ps1 -Fechar    fecha so as copias de teste
#   ambiente-teste.ps1 -Zerar     fecha e apaga os perfis de teste
param([switch]$Fechar, [switch]$Zerar, [int]$DebugPort = 0)
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$exe = "$root\target\release\arcacast.exe"
$data = "$root\target\ambiente-teste"

Get-Process arcacast -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
if ($Zerar -and (Test-Path $data)) { Start-Sleep 2; Remove-Item -Recurse -Force $data }
if ($Fechar -or $Zerar) { return }
if (-not (Test-Path $exe)) { throw "Compile antes: cd apps\desktop; npx tauri build --no-bundle" }

Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace Arca -Name Win -MemberDefinition @'
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool SetWindowText(IntPtr h, string t);
[DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool r);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
'@
$area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$half = [int]($area.Width / 2)
$saved = @{}; 'APPDATA', 'ARCA_PROFILE', 'WEBVIEW2_USER_DATA_FOLDER', 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS' | ForEach-Object { $saved[$_] = [Environment]::GetEnvironmentVariable($_) }
$i = 0
$apps = foreach ($name in 'Ana', 'Beto', 'Caio') {
    New-Item -ItemType Directory -Force "$data\web-$name" | Out-Null
    $env:APPDATA = $data
    $env:ARCA_PROFILE = $name
    $env:WEBVIEW2_USER_DATA_FOLDER = "$data\web-$name"
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = if ($DebugPort) { "--remote-debugging-port=$($DebugPort + $i)" } else { $null }
    [pscustomobject]@{ Name = $name; Proc = Start-Process $exe -PassThru }
    $i++
}
foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }

Start-Sleep 4
$i = 0
foreach ($a in $apps) {
    $a.Proc.Refresh()
    $h = $a.Proc.MainWindowHandle
    if ($h -ne [IntPtr]::Zero) {
        [void][Arca.Win]::SetWindowText($h, "ArcaCast - $($a.Name) (teste)")
        # Ana e Beto lado a lado; Caio comeca minimizado.
        if ($i -lt 2) { [void][Arca.Win]::MoveWindow($h, $area.X + $half * $i, $area.Y, $half, [Math]::Min(760, $area.Height), $true) }
        else { [void][Arca.Win]::ShowWindow($h, 6) }
    }
    "$($a.Name): processo $($a.Proc.Id), janela $h"
    $i++
}
