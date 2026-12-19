<#
  Кнопки эфира. Работает в фоне и ловит горячие клавиши в любой программе (в том числе поверх игры):
    Ctrl+Shift+F9   запустить слив следующего промокода (окно с отсчётом в оверлее)
    Ctrl+Shift+F10  разыграть подарок сейчас (пропустить таймер)
    Ctrl+Shift+F11  отменить текущий раунд розыгрыша без победителя (таймер пойдёт заново)
    Ctrl+Shift+F12  включить или выключить розыгрыши по таймеру

  Запуск:  powershell -ExecutionPolicy Bypass -File stream-drop-hotkey.ps1 -Server "https://адрес-сервера" -OverlayKey "КЛЮЧ"
  Адрес и ключ показывает меню сервера: пункт 15, «Адреса для эфира».
#>
param(
    [Parameter(Mandatory = $true)][string]$Server,
    [Parameter(Mandatory = $true)][string]$OverlayKey,
    [int]$Seconds = 30
)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Windows.Forms;
public class StreamHotKeys : NativeWindow, IDisposable {
    [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr h, int id, uint mod, uint vk);
    [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr h, int id);
    public event Action<int> Pressed;
    public StreamHotKeys() { CreateHandle(new CreateParams()); }
    public bool Register(int id, uint mod, uint vk) { return RegisterHotKey(Handle, id, mod, vk); }
    protected override void WndProc(ref Message m) {
        if (m.Msg == 0x0312 && Pressed != null) Pressed((int)m.WParam);
        base.WndProc(ref m);
    }
    public void Dispose() { for (int i = 1; i <= 8; i++) UnregisterHotKey(Handle, i); DestroyHandle(); }
}
"@

$Server = $Server.TrimEnd('/')
$base = "$Server/overlay"
# id => @(клавиша, описание, адрес)
$actions = @{
    1 = @('F9',  'слив промокода',            "$base/drop?key=$OverlayKey&seconds=$Seconds")
    2 = @('F10', 'розыгрыш сейчас',           "$base/raffle?key=$OverlayKey&action=skip")
    3 = @('F11', 'отмена раунда',             "$base/raffle?key=$OverlayKey&action=cancel")
}
$hot = New-Object StreamHotKeys
$ok = $true
foreach ($id in $actions.Keys) {
    $vk = [uint32][int][System.Windows.Forms.Keys]::($actions[$id][0])
    # 2 = Ctrl, 4 = Shift
    if (-not $hot.Register($id, 6, $vk)) { Write-Host "Клавиша Ctrl+Shift+$($actions[$id][0]) занята другой программой." -ForegroundColor Red; $ok = $false }
}
if (-not $hot.Register(4, 6, [uint32][int][System.Windows.Forms.Keys]::F12)) { Write-Host "Клавиша Ctrl+Shift+F12 занята другой программой." -ForegroundColor Red; $ok = $false }
if (-not $ok) { Write-Host "Часть клавиш не заработает." -ForegroundColor Yellow }

function Send-Call([string]$url, [string]$what) {
    try {
        $r = Invoke-RestMethod -Uri $url -Method Get -TimeoutSec 8
        [console]::Beep(880, 120); [console]::Beep(1320, 160)
        Write-Host ("{0:HH:mm:ss}  готово: {1}" -f (Get-Date), $what)
        return $r
    } catch {
        [console]::Beep(220, 400)
        $msg = $_.ErrorDetails.Message; if (-not $msg) { $msg = $_.Exception.Message }
        Write-Host ("{0:HH:mm:ss}  не вышло ({1}): {2}" -f (Get-Date), $what, $msg) -ForegroundColor Red
    }
}

$hot.add_Pressed({
    param($id)
    if ($id -eq 4) {
        # переключатель: смотрим, включён ли розыгрыш, и делаем наоборот
        $st = Invoke-RestMethod -Uri "$base/state?key=$OverlayKey" -TimeoutSec 8
        $next = if ($st.raffle.on) { 'stop' } else { 'start' }
        $null = Send-Call "$base/raffle?key=$OverlayKey&action=$next" $(if ($next -eq 'start') { 'розыгрыш включён' } else { 'розыгрыш выключен' })
    } elseif ($actions.ContainsKey($id)) {
        $null = Send-Call $actions[$id][2] $actions[$id][1]
    }
})
Write-Host "Готово. Ctrl+Shift+F9 слив промокода, F10 разыграть сейчас, F11 отменить раунд, F12 вкл/выкл розыгрыш. Закрыть: окно или Ctrl+C."
[System.Windows.Forms.Application]::Run()
