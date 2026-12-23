# Jalankan Sorot.exe, tangkap jendelanya jadi PNG, lalu tutup.
# Pakai: pwsh tools/screenshot.ps1 -Exe path\ke\Sorot.exe -Out docs\screenshot.png
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Out
)

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class WinCap {
    public delegate bool EnumProc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }

    public static List<IntPtr> WindowsOf(uint pid) {
        var list = new List<IntPtr>();
        EnumWindows((h, p) => {
            uint owner;
            GetWindowThreadProcessId(h, out owner);
            if (owner == pid && IsWindowVisible(h)) list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list;
    }
    public static string Title(IntPtr h) {
        var sb = new StringBuilder(256);
        GetWindowText(h, sb, 256);
        return sb.ToString();
    }
}
"@

$proc = Start-Process -FilePath $Exe -PassThru
try {
    $deadline = (Get-Date).AddSeconds(45)
    $handle = [IntPtr]::Zero
    $rect = New-Object WinCap+RECT
    while ((Get-Date) -lt $deadline) {
        $proc.Refresh()
        if ($proc.HasExited) { throw "Sorot keluar sebelum jendelanya muncul (kode $($proc.ExitCode))." }
        $best = 0
        foreach ($h in [WinCap]::WindowsOf([uint32]$proc.Id)) {
            $r = New-Object WinCap+RECT
            [WinCap]::GetWindowRect($h, [ref]$r) | Out-Null
            $w = $r.Right - $r.Left; $hh = $r.Bottom - $r.Top
            Write-Host "jendela: '$([WinCap]::Title($h))' ${w}x${hh} di $($r.Left),$($r.Top)"
            if ($w -ge 400 -and $hh -ge 300 -and ($w * $hh) -gt $best) {
                $best = $w * $hh; $handle = $h; $rect = $r
            }
        }
        if ($handle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 500
    }
    if ($handle -eq [IntPtr]::Zero) { throw "Jendela Sorot yang layak tidak muncul dalam 45 detik." }

    [WinCap]::ShowWindow($handle, 9) | Out-Null  # SW_RESTORE
    [WinCap]::SetForegroundWindow($handle) | Out-Null
    Start-Sleep -Seconds 3
    [WinCap]::GetWindowRect($handle, [ref]$rect) | Out-Null
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    Write-Host "Menangkap jendela ${w}x${h} di $($rect.Left),$($rect.Top)"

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
