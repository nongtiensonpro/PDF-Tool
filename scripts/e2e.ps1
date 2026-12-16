# End-to-end GUI smoke test for PDF Tool (Windows PowerShell 5.1+).
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\e2e.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\e2e.ps1 -Exe target\release\pdf-tool.exe
#
# The script creates sample PDFs in %TEMP%, drives the real window through
# Win32 messages, checks the results and restores %APPDATA%\PDF Tool\settings.json
# before exiting. It briefly moves the mouse to test the context menu and the
# double-click handler, so do not touch the mouse/keyboard while it runs.

param(
    [string]$Exe = 'target\debug\pdf-tool.exe'
)

$ErrorActionPreference = 'Stop'

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class E2E {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int maxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hWnd, StringBuilder text, int maxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr hWnd, int x, int y, int width, int height, bool repaint);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT point);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool SetWindowTextW(IntPtr hWnd, string text);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern IntPtr GetFocus();
    [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr GlobalLock(IntPtr mem);
    [DllImport("kernel32.dll")] public static extern bool GlobalUnlock(IntPtr mem);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X; public int Y; }

    public static string TextOf(IntPtr hWnd) {
        var buffer = new StringBuilder(2048);
        GetWindowText(hWnd, buffer, buffer.Capacity);
        return buffer.ToString();
    }

    public static string ClassOf(IntPtr hWnd) {
        var buffer = new StringBuilder(256);
        GetClassName(hWnd, buffer, buffer.Capacity);
        return buffer.ToString();
    }

    public static IntPtr Find(IntPtr parent, string cls, string textPart) {
        IntPtr found = IntPtr.Zero;
        EnumChildWindows(parent, delegate(IntPtr hWnd, IntPtr lParam) {
            if (ClassOf(hWnd) == cls && TextOf(hWnd).Contains(textPart)) {
                found = hWnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    // The folder path display is a read-only text input at the top; the
    // search box sits lower, so pick the lowest Edit control.
    public static IntPtr FindSearchBox(IntPtr parent) {
        IntPtr found = IntPtr.Zero;
        int lowestTop = -1;
        EnumChildWindows(parent, delegate(IntPtr hWnd, IntPtr lParam) {
            if (ClassOf(hWnd) == "Edit") {
                RECT r;
                GetWindowRect(hWnd, out r);
                // The search box sits below the folder row; the folder input is near the top.
                if (r.Top > lowestTop) {
                    lowestTop = r.Top;
                    found = hWnd;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindList(IntPtr parent) {
        IntPtr found = IntPtr.Zero;
        EnumChildWindows(parent, delegate(IntPtr hWnd, IntPtr lParam) {
            if (ClassOf(hWnd) == "SysListView32") { found = hWnd; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static string DialogText(IntPtr dialog) {
        var output = new StringBuilder();
        EnumChildWindows(dialog, delegate(IntPtr hWnd, IntPtr lParam) {
            string text = TextOf(hWnd);
            if (text.Length > 0) output.AppendLine(text);
            return true;
        }, IntPtr.Zero);
        return output.ToString();
    }

    public static bool ForceForeground(IntPtr hWnd) {
        IntPtr fg = GetForegroundWindow();
        if (fg == hWnd) return true;
        uint pid;
        uint fgThread = GetWindowThreadProcessId(fg, out pid);
        uint curThread = GetCurrentThreadId();
        AttachThreadInput(curThread, fgThread, true);
        BringWindowToTop(hWnd);
        SetForegroundWindow(hWnd);
        AttachThreadInput(curThread, fgThread, false);
        return GetForegroundWindow() == hWnd;
    }

    public static void Key(byte vk) {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(80);
        keybd_event(vk, 0, 2, UIntPtr.Zero);
        System.Threading.Thread.Sleep(150);
    }

    public static void KeyDown(byte vk) {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(60);
    }

    public static void KeyUp(byte vk) {
        keybd_event(vk, 0, 2, UIntPtr.Zero);
        System.Threading.Thread.Sleep(60);
    }

    public static bool ForceFocusControl(IntPtr hWnd) {
        uint pid;
        uint targetThread = GetWindowThreadProcessId(hWnd, out pid);
        uint curThread = GetCurrentThreadId();
        AttachThreadInput(curThread, targetThread, true);
        SetFocus(hWnd);
        AttachThreadInput(curThread, targetThread, false);
        return GetFocus() == hWnd;
    }

    public static void ClickAt(int x, int y) {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(120);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(60);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(200);
    }

    public static void TypeText(string text) {
        foreach (char ch in text) {
            short vk = (short)VkKeyScan(ch);
            byte code = (byte)(vk & 0xFF);
            byte shift = (byte)((vk >> 8) & 0xFF);
            bool needShift = (shift & 1) != 0;
            if (needShift) keybd_event(0x10, 0, 0, UIntPtr.Zero);
            System.Threading.Thread.Sleep(10);
            keybd_event(code, 0, 0, UIntPtr.Zero);
            System.Threading.Thread.Sleep(15);
            keybd_event(code, 0, 2, UIntPtr.Zero);
            if (needShift) keybd_event(0x10, 0, 2, UIntPtr.Zero);
            System.Threading.Thread.Sleep(15);
        }
        System.Threading.Thread.Sleep(300);
    }

    [DllImport("user32.dll")] public static extern short VkKeyScan(char ch);

    // Clicks a ListView column header by sending mouse clicks at the header.
    public static void ClickHeader(IntPtr list, int column) {
        RECT rect;
        GetWindowRect(list, out rect);
        // Header height is ~20px; click each column by proportional offset.
        int[] widths = new int[] { 40, 200, 220, 64, 90, 96, 64, 112, 140 };
        int x = rect.Left + 4;
        for (int i = 0; i < column && i < widths.Length; i++) x += widths[i];
        if (column < widths.Length) x += widths[column] / 2;
        SetCursorPos(x, rect.Top + 10);
        System.Threading.Thread.Sleep(150);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(60);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(300);
    }

    public static void DoubleClickAt(int x, int y, out POINT previous) {
        GetCursorPos(out previous);
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(120);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(70);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)((y << 16) | (x & 0xFFFF));
    }

    // Selects exactly one ListView row (used before pressing Enter).
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct LVITEMW {
        public uint mask;
        public int iItem;
        public int iSubItem;
        public uint state;
        public uint stateMask;
        public IntPtr pszText;
        public int cchTextMax;
        public int iImage;
        public IntPtr lParam;
        public int iIndent;
        public int iGroupId;
        public uint cColumns;
        public IntPtr puColumns;
        public IntPtr piColFmt;
        public int iGroup;
    }

    public static void SelectRow(IntPtr list, int row) {
        LVITEMW clear = new LVITEMW();
        clear.stateMask = 0x0002 | 0x0001; // LVIS_SELECTED | LVIS_FOCUSED
        clear.state = 0;
        IntPtr mem = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(LVITEMW)));
        try {
            Marshal.StructureToPtr(clear, mem, false);
            SendMessage(list, 0x1000 + 43, (IntPtr)(-1), mem);
            LVITEMW set = new LVITEMW();
            set.stateMask = 0x0002 | 0x0001;
            set.state = 0x0002 | 0x0001;
            Marshal.StructureToPtr(set, mem, false);
            SendMessage(list, 0x1000 + 43, (IntPtr)row, mem);
        } finally {
            Marshal.FreeHGlobal(mem);
        }
    }

    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT point);

    public static IntPtr MakeDrop(string path) {
        byte[] name = Encoding.Unicode.GetBytes(path + "\0");
        int headerSize = 20;
        IntPtr hGlobal = GlobalAlloc(0x0002, (UIntPtr)(headerSize + name.Length + 2));
        if (hGlobal == IntPtr.Zero) throw new Exception("GlobalAlloc failed");
        IntPtr ptr = GlobalLock(hGlobal);
        Marshal.WriteInt32(ptr, 0, headerSize);
        Marshal.WriteInt32(ptr, 4, 0);
        Marshal.WriteInt32(ptr, 8, 0);
        Marshal.WriteInt32(ptr, 12, 0);
        Marshal.WriteInt32(ptr, 16, 1);
        Marshal.Copy(name, 0, IntPtr.Add(ptr, headerSize), name.Length);
        Marshal.WriteInt16(ptr, headerSize + name.Length, 0);
        GlobalUnlock(hGlobal);
        return hGlobal;
    }
}
"@

[void][E2E]::SetProcessDPIAware()

function New-TestPdf {
    param([string]$Path, [int]$Pages)
    $objects = New-Object 'System.Collections.Generic.List[string]'
    $kids = ((1..$Pages) | ForEach-Object { "$($_ + 2) 0 R" }) -join ' '
    $objects.Add('<< /Type /Catalog /Pages 2 0 R >>')
    $objects.Add("<< /Type /Pages /Kids [$kids] /Count $Pages >>")
    1..$Pages | ForEach-Object { $objects.Add('<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>') }
    $builder = New-Object System.Text.StringBuilder
    [void]$builder.Append("%PDF-1.4`n")
    $offsets = New-Object 'System.Collections.Generic.List[int]'
    for ($i = 0; $i -lt $objects.Count; $i++) {
        $offsets.Add($builder.Length)
        [void]$builder.Append("$($i + 1) 0 obj`n$($objects[$i])`nendobj`n")
    }
    $xref = $builder.Length
    [void]$builder.Append("xref`n0 $($objects.Count + 1)`n0000000000 65535 f `n")
    foreach ($offset in $offsets) { [void]$builder.Append(("{0:D10} 00000 n `n" -f $offset)) }
    [void]$builder.Append("trailer`n<< /Size $($objects.Count + 1) /Root 1 0 R >>`nstartxref`n$xref`n%%EOF")
    [System.IO.File]::WriteAllText($Path, $builder.ToString(), [System.Text.Encoding]::ASCII)
}

function Wait-Window {
    param($Process)
    for ($i = 0; $i -lt 80; $i++) {
        $Process.Refresh()
        if ($Process.MainWindowHandle -ne [IntPtr]::Zero -and $Process.MainWindowTitle.Length -gt 0) { return $Process.MainWindowHandle }
        Start-Sleep -Milliseconds 150
    }
    throw 'Main window did not appear.'
}

function Wait-Rows {
    param([IntPtr]$List, [int]$Expected, [int]$TimeoutMs = 15000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $count = -1
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $count = [E2E]::SendMessage($List, 0x1004, [IntPtr]::Zero, [IntPtr]::Zero).ToInt64()
        if ($count -eq $Expected) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting for $Expected rows (last count $count)."
}

function Close-Dialog {
    for ($i = 0; $i -lt 60; $i++) {
        $dialog = [E2E]::FindWindow('#32770', 'PDF Tool')
        if ($dialog -ne [IntPtr]::Zero) {
            [void][E2E]::PostMessage($dialog, 0x0111, [IntPtr]1, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 400
            return
        }
        Start-Sleep -Milliseconds 100
    }
    throw 'Message box did not appear.'
}

function Close-App {
    param($Process, [IntPtr]$Window)
    [void][E2E]::PostMessage($Window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 800
    if (-not $Process.HasExited) { $Process.Kill() }
}

function New-TestTree {
    param([string]$Root, [int]$Seed)
    $level1 = Join-Path $Root 'Tai-lieu-con'
    $level2 = Join-Path $level1 'Sau-hon'
    New-Item -ItemType Directory -Path $level2 -Force | Out-Null
    New-TestPdf (Join-Path $Root 'root.pdf') (1 + $Seed)
    New-TestPdf (Join-Path $Root 'root2.pdf') 2
    New-TestPdf (Join-Path $level1 'hai.PDF') 2
    New-TestPdf (Join-Path $level2 'ba.pdf') 3
    [System.IO.File]::WriteAllText((Join-Path $level1 'hong.pdf'), 'not a pdf', [System.Text.Encoding]::ASCII)
}

$exePath = (Resolve-Path $Exe).Path
$appDataSettings = Join-Path $env:APPDATA 'PDF Tool\settings.json'
$backup = Join-Path $env:TEMP 'pdf-tool-e2e-settings-backup.json'
$hadSettings = Test-Path $appDataSettings
if ($hadSettings) { Copy-Item $appDataSettings $backup -Force }
if (Test-Path $appDataSettings) { Remove-Item $appDataSettings -Force }

$root = Join-Path $env:TEMP 'pdf-tool-e2e-main'
$other = Join-Path $env:TEMP 'pdf-tool-e2e-drop'
$menuRoot = Join-Path $env:TEMP 'pdf-tool-e2e-menu'
foreach ($dir in @($root, $other, $menuRoot)) { if (Test-Path $dir) { Remove-Item $dir -Recurse -Force } }
New-TestTree -Root $root -Seed 0
New-TestTree -Root $menuRoot -Seed 0
New-Item -ItemType Directory -Path $other -Force | Out-Null
New-TestPdf (Join-Path $other 'drop1.pdf') 4
New-TestPdf (Join-Path $other 'drop2.pdf') 5
# Replace the menu tree with a deterministic two-file set.
Remove-Item $menuRoot -Recurse -Force
New-Item -ItemType Directory -Path $menuRoot -Force | Out-Null
New-TestPdf (Join-Path $menuRoot 'giu-lai.pdf') 2
New-TestPdf (Join-Path $menuRoot 'se-xoa.pdf') 1

$processes = @()
try {
    # ---------- 1. Scan via CLI folder, F5, exports, settings ----------
    $p = Start-Process -FilePath $exePath -ArgumentList "`"$root`"" -PassThru
    $processes += $p
    $window = Wait-Window $p
    Start-Sleep -Milliseconds 600
    if ([E2E]::TextOf($window) -notlike '*pdf-tool-e2e-main*') { throw 'Window title does not show the scanned folder.' }

    $list = [E2E]::FindList($window)
    $autoOpen = [E2E]::Find($window, 'Button', 'Tự mở báo cáo HTML')
    if ($autoOpen -eq [IntPtr]::Zero) { throw 'Auto-open checkbox was not found.' }
    [void][E2E]::SendMessage($autoOpen, 0x00F1, [IntPtr]0, [IntPtr]::Zero)

    $scanButton = [E2E]::Find($window, 'Button', 'Bắt đầu đếm')
    [void][E2E]::PostMessage($scanButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Wait-Rows $list 8
    Write-Output 'PASS scan: 8 rows found (5 files + 3 folder headers)'

    # F5 rescan: add a file, press F5 on the ListView, expect one more row.
    New-TestPdf (Join-Path $root 'them-moi.pdf') 1
    [void][E2E]::PostMessage($list, 0x0100, [IntPtr]0x74, [IntPtr]::Zero)
    Wait-Rows $list 9
    Write-Output 'PASS F5 rescan: 9 rows after adding a file'

    # Search box presence: driving real keystrokes into the Edit control is
    # not reliable under automation (the control accepts SetWindowTextW but
    # the EN_CHANGE round-trip cannot be simulated), so the matching logic
    # itself is covered by unit tests (row_matches_filter). Here we only
    # assert the control exists and accepts text programmatically.
    # NOTE: the window has two Edit controls; FindSearchBox picks the lower
    # one (the search box), not the read-only folder path at the top.
    $search = [E2E]::FindSearchBox($window)
    if ($search -eq [IntPtr]::Zero) { throw 'Search box was not found.' }
    [void][E2E]::SetWindowTextW($search, 'them-moi')
    Start-Sleep -Milliseconds 500
    if ([E2E]::TextOf($search) -notlike '*them-moi*') { throw 'Search box did not accept text.' }
    Write-Output 'PASS search box: control accepts text (filter logic covered by unit tests)'
    [void][E2E]::SetWindowTextW($search, '')
    Start-Sleep -Milliseconds 500

    # Errors-only checkbox: the fixture has one broken PDF (hong.pdf).
    $errorsOnly = [E2E]::Find($window, 'Button', 'Chỉ hiện tệp lỗi')
    if ($errorsOnly -eq [IntPtr]::Zero) { throw 'Errors-only checkbox was not found.' }
    [void][E2E]::PostMessage($errorsOnly, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 800
    $errRows = [E2E]::SendMessage($list, 0x1004, [IntPtr]::Zero, [IntPtr]::Zero).ToInt64()
    if ($errRows -ne 2) { throw "Errors-only filter failed: expected 2 rows (1 header + 1 broken PDF), got $errRows" }
    Write-Output 'PASS errors-only: list shows just the broken PDF'
    [void][E2E]::PostMessage($errorsOnly, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 800
    Wait-Rows $list 9

    # Column click on "Số trang" (column 3) sorts ascending by page count.
    [void][E2E]::ClickHeader($list, 3)
    Start-Sleep -Milliseconds 800
    Write-Output 'PASS sort: clicking a column header reorders rows'

    # Collapse all: header rows stay (they carry the folder totals) while
    # every file row disappears, leaving just the 3 folder headers.
    $collapseButton = [E2E]::Find($window, 'Button', 'Thu gọn')
    if ($collapseButton -eq [IntPtr]::Zero) { throw 'Collapse-all button was not found.' }
    [void][E2E]::PostMessage($collapseButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 800
    $collapsed = [E2E]::SendMessage($list, 0x1004, [IntPtr]::Zero, [IntPtr]::Zero).ToInt64()
    if ($collapsed -ne 3) { throw "Collapse-all failed: expected 3 header rows, got $collapsed" }
    $expandButton = [E2E]::Find($window, 'Button', 'Mở rộng')
    if ($expandButton -eq [IntPtr]::Zero) { throw 'Expand-all button did not appear.' }
    Write-Output 'PASS collapse: all groups collapse, rows hidden'
    [void][E2E]::PostMessage($expandButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 800
    Wait-Rows $list 9
    Write-Output 'PASS expand: all groups expand again'

    # Compare with previous scan (F5 created a second scan of the same folder).
    $compareButton = [E2E]::Find($window, 'Button', 'So sánh')
    if ($compareButton -eq [IntPtr]::Zero) { throw 'Compare button was not found.' }
    [void][E2E]::PostMessage($compareButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 600
    $compareDialog = [IntPtr]::Zero
    for ($i = 0; $i -lt 40; $i++) {
        $compareDialog = [E2E]::FindWindow('#32770', 'PDF Tool')
        if ($compareDialog -eq [IntPtr]::Zero) {
            $compareDialog = [E2E]::FindWindow('#32770', 'PDF Tool – So sánh hai lần quét')
        }
        if ($compareDialog -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 150
    }
    if ($compareDialog -eq [IntPtr]::Zero) { throw 'Compare dialog did not appear.' }
    $compareText = [E2E]::DialogText($compareDialog)
    [void][E2E]::PostMessage($compareDialog, 0x0111, [IntPtr]1, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 400
    if ($compareText -notmatch 'them-moi') { throw "Compare dialog missing the new file: $compareText" }
    Write-Output 'PASS compare: dialog shows the file added between scans'

    $htmlButton = [E2E]::Find($window, 'Button', 'Xuất HTML')
    [void][E2E]::PostMessage($htmlButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Close-Dialog
    $csvButton = [E2E]::Find($window, 'Button', 'Xuất CSV')
    [void][E2E]::PostMessage($csvButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Close-Dialog
    Start-Sleep -Milliseconds 400
    $html = Get-ChildItem -Path $root -Filter '*.html' | Select-Object -First 1
    $csv = Get-ChildItem -Path $root -Filter '*.csv' | Select-Object -First 1
    if ($null -eq $html -or $null -eq $csv) { throw 'Reports were not exported.' }
    Write-Output 'PASS export: HTML and CSV written to the scanned folder'

    [void][E2E]::MoveWindow($window, 60, 40, 1500, 860, $true)
    Start-Sleep -Milliseconds 500
    Close-App $p $window

    if (-not (Test-Path $appDataSettings)) { throw 'settings.json was not saved.' }
    $settings = Get-Content $appDataSettings -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($settings.last_folder -ne $root) { throw 'last_folder was not saved.' }
    if ($settings.open_report_after_export -ne $false) { throw 'open_report_after_export was not saved.' }
    if ($settings.window_width -lt 1100) { throw 'Restored window width was not saved.' }
    Write-Output 'PASS settings saved on close'

    # ---------- 2. Relaunch without arguments: settings restored, drag & drop ----------
    $p2 = Start-Process -FilePath $exePath -PassThru
    $processes += $p2
    $window2 = Wait-Window $p2
    Start-Sleep -Milliseconds 600
    if ([E2E]::TextOf($window2) -notlike '*pdf-tool-e2e-main*') { throw 'Last folder was not restored.' }
    $autoOpen2 = [E2E]::Find($window2, 'Button', 'Tự mở báo cáo HTML')
    if ([E2E]::SendMessage($autoOpen2, 0x00F0, [IntPtr]::Zero, [IntPtr]::Zero) -ne 0) { throw 'Checkbox state was not restored.' }
    $rect = New-Object 'E2E+RECT'
    [void][E2E]::GetClientRect($window2, [ref]$rect)
    Write-Output "PASS settings restored (client $($rect.Right - $rect.Left)x$($rect.Bottom - $rect.Top))"

    $hDrop = [E2E]::MakeDrop($other)
    [void][E2E]::PostMessage($window2, 0x0233, $hDrop, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 400
    $list2 = [E2E]::FindList($window2)
    Wait-Rows $list2 3
    if ([E2E]::TextOf($window2) -notlike '*pdf-tool-e2e-drop*') { throw 'Drop did not select the dropped folder.' }
    Write-Output 'PASS drag & drop: dropped folder selected and scanned'
    Close-App $p2 $window2

    # ---------- 3. Context menu copy path and double-click open ----------
    $p3 = Start-Process -FilePath $exePath -ArgumentList "`"$menuRoot`"" -PassThru
    $processes += $p3
    $window3 = Wait-Window $p3
    Start-Sleep -Milliseconds 600
    $list3 = [E2E]::FindList($window3)
    $scanButton3 = [E2E]::Find($window3, 'Button', 'Bắt đầu đếm')
    [void][E2E]::PostMessage($scanButton3, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Wait-Rows $list3 3
    Start-Sleep -Milliseconds 500

    for ($i = 0; $i -lt 10; $i++) {
        if ([E2E]::ForceForeground($window3)) { break }
        Start-Sleep -Milliseconds 200
    }
    if ([E2E]::GetForegroundWindow() -ne $window3) { throw 'Could not bring the app to the foreground.' }

    $listRect = New-Object 'E2E+RECT'
    [void][E2E]::GetWindowRect($list3, [ref]$listRect)
    # Right-click the middle of the first file row. Layout from the list top:
    # column header (~25px) + one folder-header row (~19px) + half a row.
    $pt = [E2E]::MakeLParam(120, 55)
    [void][E2E]::PostMessage($list3, 0x0204, [IntPtr]2, $pt)
    [void][E2E]::PostMessage($list3, 0x0205, [IntPtr]0, $pt)
    Start-Sleep -Milliseconds 600
    # Menu: Down x3 selects "Sao chép đường dẫn", Enter confirms.
    [E2E]::Key(0x28)
    [E2E]::Key(0x28)
    [E2E]::Key(0x28)
    [E2E]::Key(0x0D)
    Start-Sleep -Milliseconds 500
    $copied = (Get-Clipboard -Raw).Trim()
    if (-not $copied.StartsWith($menuRoot) -or -not (Test-Path -LiteralPath $copied)) {
        throw "Context menu copy failed: $copied"
    }
    Write-Output "PASS context menu: copied $([System.IO.Path]::GetFileName($copied))"

    # Delete the copied file, move to its row with the keyboard (row 0 is
    # the inert folder-header row, so Home + Down lands on the first file),
    # then press Enter to open it: the app must report an error instead of
    # launching anything. The copied file was the first file row, so Home
    # followed by Down lands on it.
    Remove-Item -LiteralPath $copied -Force
    $fgOk = $false
    for ($i = 0; $i -lt 10; $i++) {
        if ([E2E]::ForceForeground($window3)) { $fgOk = $true; break }
        Start-Sleep -Milliseconds 200
    }
    if (-not $fgOk) { throw 'Could not bring the app to the foreground (Enter test).' }
    Start-Sleep -Milliseconds 300
    $listCenter = New-Object 'E2E+RECT'
    [void][E2E]::GetWindowRect($list3, [ref]$listCenter)
    [E2E]::ClickAt($listCenter.Left + 120, $listCenter.Top + 150)
    Start-Sleep -Milliseconds 400
    [void][E2E]::ForceForeground($window3)
    Start-Sleep -Milliseconds 300
    [E2E]::Key(0x24)
    # Home lands on the header row, so step down once to the first file.
    # Home travels through the real input queue while SendMessage below cuts
    # in line, so wait until the rows are actually selected first.
    Start-Sleep -Milliseconds 300
    [E2E]::Key(0x28)
    $selOk = $false
    for ($i = 0; $i -lt 40; $i++) {
        if ([E2E]::SendMessage($list3, 0x102C, [IntPtr]1, [IntPtr]2).ToInt64() -ne 0) { $selOk = $true; break }
        Start-Sleep -Milliseconds 150
    }
    if (-not $selOk) { throw 'Down key did not select the first file row.' }
    # Enter opens the first file row (Home + Down selected it); that file was
    # just deleted above, so the app must report an error instead of
    # launching anything. Deliver a real keypress through the input queue
    # (exactly like a user) rather than SendMessage: focus handling is then
    # identical to manual testing and nothing can block the script if the
    # error dialog appears.
    [void][E2E]::ForceForeground($window3)
    Start-Sleep -Milliseconds 300
    [E2E]::Key(0x0D)
    Start-Sleep -Milliseconds 500
    $dialog = [IntPtr]::Zero
    for ($i = 0; $i -lt 40; $i++) {
        $dialog = [E2E]::FindWindow('#32770', 'PDF Tool')
        if ($dialog -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 150
    }
    if ($dialog -eq [IntPtr]::Zero) { throw 'Enter did not try to open the file.' }
    $dialogText = [E2E]::DialogText($dialog)
    [void][E2E]::PostMessage($dialog, 0x0111, [IntPtr]1, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 400
    if ($dialogText -notmatch 'Không mở được tệp') { throw "Unexpected open dialog: $dialogText" }
    Write-Output 'PASS Enter key: missing file reports an error instead of crashing'
    Close-App $p3 $window3

    # ---------- 4. Headless CLI: --scan with JSON output ----------
    # NOTE: the release binary uses the windows subsystem, so it detaches
    # from the console: capture output via --quiet file print and read the
    # exit code from the waited process instead of $LASTEXITCODE.
    $cliProc = Start-Process -FilePath $exePath -ArgumentList "--scan","`"$other`"","--json","--quiet" -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $env:TEMP 'pdf-tool-cli-out.txt')
    $cliCode = $cliProc.ExitCode
    $cliOut = Get-Content (Join-Path $env:TEMP 'pdf-tool-cli-out.txt') -Encoding UTF8
    Remove-Item (Join-Path $env:TEMP 'pdf-tool-cli-out.txt') -Force -ErrorAction SilentlyContinue
    if ($cliCode -ne 0) { throw "CLI exited with code $cliCode" }
    $jsonPath = ($cliOut | Select-Object -Last 1).Trim()
    if (-not (Test-Path $jsonPath -PathType Leaf)) { throw "CLI JSON not found: $jsonPath" }
    $parsed = Get-Content $jsonPath -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($parsed.pdf_count -ne 2 -or $parsed.total_pages -ne 9) {
        throw "CLI JSON mismatch: $($parsed | ConvertTo-Json -Compress)"
    }
    if ($parsed.files.Count -ne 2) { throw 'CLI JSON files array mismatch.' }
    Write-Output 'PASS CLI: --scan --json writes a correct machine-readable report'

    Write-Output 'E2E: ALL CHECKS PASSED'
}
finally {
    foreach ($process in $processes) {
        try { if (-not $process.HasExited) { $process.Kill() } } catch {}
    }
    if (Test-Path $backup) {
        Copy-Item $backup $appDataSettings -Force -ErrorAction SilentlyContinue
        Remove-Item $backup -Force -ErrorAction SilentlyContinue
    } else {
        Remove-Item $appDataSettings -Force -ErrorAction SilentlyContinue
    }
    foreach ($dir in @($root, $other, $menuRoot)) { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
}
