# Jalankan Sorot.exe, tangkap jendelanya jadi PNG, lalu tutup.
# Pakai: pwsh tools/screenshot.ps1 -Exe path\ke\Sorot.exe -Out docs\screenshot.png
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Out
)

Add-Type -AssemblyName System.Drawing

$proc = Start-Process -FilePath $Exe -PassThru
try {
    $deadline = (Get-Date).AddSeconds(30)
    $handle = [IntPtr]::Zero
    while ((Get-Date) -lt $deadline) {
        $proc.Refresh()
        if ($proc.HasExited) { throw "Sorot keluar sebelum jendelanya muncul." }
        if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
            $handle = $proc.MainWindowHandle
            break
        }
        Start-Sleep -Milliseconds 250
    }
    if ($handle -eq [IntPtr]::Zero) { throw "Jendela Sorot tidak muncul dalam 30 detik." }
    # Beri waktu gambar pertama selesai.
    Start-Sleep -Seconds 3

    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WinCap {
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
    $rect = New-Object WinCap+RECT
    [WinCap]::GetWindowRect($handle, [ref]$rect) | Out-Null
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    if ($w -lt 100 -or $h -lt 100) { throw "Ukuran jendela tidak masuk akal: ${w}x${h}" }

    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $gfx.GetHdc()
    $ok = [WinCap]::PrintWindow($handle, $dc, 2)
    $gfx.ReleaseHdc($dc)
    if (-not $ok) { throw "PrintWindow gagal." }

    # Bila hasil tangkapan hampir semua hitam, ambil langsung dari layar.
    $black = 0; $total = 0
    for ($y = 0; $y -lt $h; $y += 16) {
        for ($x = 0; $x -lt $w; $x += 16) {
            $total++
            $p = $bmp.GetPixel($x, $y)
            if ($p.R -lt 8 -and $p.G -lt 8 -and $p.B -lt 8) { $black++ }
        }
    }
    if ($total -gt 0 -and ($black / $total) -gt 0.95) {
        Write-Host "Hasil PrintWindow hitam, memakai tangkapan layar langsung."
        $gfx.CopyFromScreen($rect.Left, $rect.Top, 0, 0, (New-Object System.Drawing.Size($w, $h)))
    }

    $dir = Split-Path -Parent $Out
    if ($dir) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
    $gfx.Dispose(); $bmp.Dispose()
    Write-Host "Screenshot tersimpan: $Out (${w}x${h})"
}
finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
}
