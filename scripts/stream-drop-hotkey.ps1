<#
  Кнопка слива промокода для эфира. Работает в фоне и ловит горячую клавишу в любой программе (в том числе поверх игры):
  при нажатии просит сервер запустить слив следующего промокода, и оверлей в TikTok LIVE Studio показывает отсчёт.

  Запуск:  powershell -ExecutionPolicy Bypass -File stream-drop-hotkey.ps1 -Url "https://адрес-сервера/overlay/drop?key=КЛЮЧ"
  Адрес и ключ показывает меню сервера: пункт 15, «Адреса для эфира».
  Клавиша по умолчанию Ctrl+Shift+F9. Секунды отсчёта можно менять параметром -Seconds.
#>
param(
    [Parameter(Mandatory = $true)][string]$Url,
    [int]$Seconds = 30,
    [string]$Key = 'F9'
)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Windows.Forms;
public class DropHotKey : NativeWindow, IDisposable {
    [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr h, int id, uint mod, uint vk);
    [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr h, int id);
    public event EventHandler Pressed;
    public DropHotKey() { CreateHandle(new CreateParams()); }
    public bool Register(uint mod, uint vk) { return RegisterHotKey(Handle, 1, mod, vk); }
    protected override void WndProc(ref Message m) {
        if (m.Msg == 0x0312 && Pressed != null) Pressed(this, EventArgs.Empty);
        base.WndProc(ref m);
    }
    public void Dispose() { UnregisterHotKey(Handle, 1); DestroyHandle(); }
}
"@

$vk = [int][System.Windows.Forms.Keys]::$Key
$hot = New-Object DropHotKey
# 2 = Ctrl, 4 = Shift
if (-not $hot.Register(6, [uint32]$vk)) { Write-Host "Не получилось занять Ctrl+Shift+${Key}: клавиша уже занята другой программой." -ForegroundColor Red; exit 1 }

$target = if ($Url -match 'seconds=') { $Url } else { $Url + $(if ($Url.Contains('?')) { '&' } else { '?' }) + "seconds=$Seconds" }
$hot.add_Pressed({
    try {
        $r = Invoke-RestMethod -Uri $target -Method Get -TimeoutSec 8
        [console]::Beep(880, 120); [console]::Beep(1320, 160)
        Write-Host ("{0:HH:mm:ss}  слив запущен: {1}, код откроется через {2} с" -f (Get-Date), $r.drop.reward, $Seconds)
    } catch {
        [console]::Beep(220, 400)
        $msg = $_.ErrorDetails.Message; if (-not $msg) { $msg = $_.Exception.Message }
        Write-Host ("{0:HH:mm:ss}  не вышло: {1}" -f (Get-Date), $msg) -ForegroundColor Red
    }
})
Write-Host "Готово. Нажмите Ctrl+Shift+${Key} на эфире, чтобы запустить слив промокода. Закрыть: Ctrl+C или закрыть это окно."
[System.Windows.Forms.Application]::Run()
