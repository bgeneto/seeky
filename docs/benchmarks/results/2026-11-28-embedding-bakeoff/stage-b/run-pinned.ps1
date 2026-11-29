# Run one command under the H3 T1-emulated profile: logical CPUs 0-7, a 12 GiB
# job-object memory cap, and the Windows High Performance power plan (restored on
# exit). `bakeoff deploy` refuses a T1-emulated claim unless the process is
# actually pinned to the declared CPUs, and rolls its own quiet-window-free run,
# so it cannot go through `run-t1-emulated.ps1` (which only wraps `perf`). This
# script reproduces that profile exactly; H3 is unchanged.
#
#   pwsh -File run-pinned.ps1 -Exe <path> -Arguments @("bakeoff","embedder",...) -Log <file>

param(
    [string]$Exe = "",
    [string[]]$Arguments = @(),
    [string]$CommandLine = "",
    [string]$Cpus = "0-7",
    [UInt64]$MemoryLimitBytes = 12884901888,
    [string]$Log = "",
    [string]$WorkDirectory = "",
    [switch]$SkipPowerPlan
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$jobHelper = @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class SeekyT1JobLauncher {
    private const uint CREATE_SUSPENDED = 0x00000004;
    private const uint INFINITE = 0xFFFFFFFF;
    private const int JobObjectExtendedLimitInformation = 9;
    private const uint JOB_OBJECT_LIMIT_AFFINITY = 0x00000010;
    private const uint JOB_OBJECT_LIMIT_PROCESS_MEMORY = 0x00000100;
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFO {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public int dwX;
        public int dwY;
        public int dwXSize;
        public int dwYSize;
        public int dwXCountChars;
        public int dwYCountChars;
        public int dwFillAttribute;
        public int dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROCESS_INFORMATION {
        public IntPtr hProcess;
        public IntPtr hThread;
        public uint dwProcessId;
        public uint dwThreadId;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObjectW(IntPtr lpJobAttributes, string lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(
        IntPtr hJob, int infoType, ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION lpJobObjectInfo,
        uint cbJobObjectInfoLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateProcessW(
        string lpApplicationName, string lpCommandLine, IntPtr lpProcessAttributes,
        IntPtr lpThreadAttributes, bool bInheritHandles, uint dwCreationFlags,
        IntPtr lpEnvironment, string lpCurrentDirectory, ref STARTUPINFO lpStartupInfo,
        out PROCESS_INFORMATION lpProcessInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint ResumeThread(IntPtr hThread);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeProcess(IntPtr hProcess, out uint lpExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    public static int Run(string commandLine, string workingDirectory, ulong affinityMask,
                          ulong memoryLimitBytes) {
        IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
        if (job == IntPtr.Zero) {
            throw new Win32Exception(Marshal.GetLastWin32Error(), "CreateJobObjectW failed");
        }
        try {
            var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_AFFINITY | JOB_OBJECT_LIMIT_PROCESS_MEMORY |
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            info.BasicLimitInformation.Affinity = new UIntPtr(affinityMask);
            info.ProcessMemoryLimit = new UIntPtr(memoryLimitBytes);
            uint size = (uint)Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, ref info, size)) {
                throw new Win32Exception(Marshal.GetLastWin32Error(), "SetInformationJobObject failed");
            }
            var si = new STARTUPINFO();
            si.cb = Marshal.SizeOf(typeof(STARTUPINFO));
            PROCESS_INFORMATION pi;
            if (!CreateProcessW(null, commandLine, IntPtr.Zero, IntPtr.Zero, true,
                                CREATE_SUSPENDED, IntPtr.Zero, workingDirectory, ref si, out pi)) {
                throw new Win32Exception(Marshal.GetLastWin32Error(), "CreateProcessW failed");
            }
            try {
                if (!AssignProcessToJobObject(job, pi.hProcess)) {
                    throw new Win32Exception(Marshal.GetLastWin32Error(), "AssignProcessToJobObject failed");
                }
                if (ResumeThread(pi.hThread) == 0xFFFFFFFF) {
                    throw new Win32Exception(Marshal.GetLastWin32Error(), "ResumeThread failed");
                }
                WaitForSingleObject(pi.hProcess, INFINITE);
                uint exitCode;
                if (!GetExitCodeProcess(pi.hProcess, out exitCode)) {
                    throw new Win32Exception(Marshal.GetLastWin32Error(), "GetExitCodeProcess failed");
                }
                return unchecked((int)exitCode);
            } finally {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
        } finally {
            CloseHandle(job);
        }
    }
}
"@

function Parse-CpuMask {
    param([Parameter(Mandatory = $true)][string]$Spec)
    [UInt64]$mask = 0
    foreach ($part in $Spec.Split(",")) {
        $trimmed = $part.Trim()
        if ($trimmed -eq "") { throw "Empty CPU entry in '$Spec'" }
        if ($trimmed.Contains("-")) {
            $bounds = $trimmed.Split("-")
            if ($bounds.Count -ne 2) { throw "Invalid CPU range '$trimmed'" }
            $start = [int]$bounds[0]; $end = [int]$bounds[1]
            if ($start -lt 0 -or $end -lt $start -or $end -ge 64) { throw "CPU range out of 0..63" }
            for ($cpu = $start; $cpu -le $end; $cpu++) { $mask = $mask -bor ([UInt64]1 -shl $cpu) }
        } else {
            $cpu = [int]$trimmed
            if ($cpu -lt 0 -or $cpu -ge 64) { throw "CPU index out of 0..63" }
            $mask = $mask -bor ([UInt64]1 -shl $cpu)
        }
    }
    return $mask
}

function Quote-WinArg {
    param([string]$Value)
    if ($Value -eq "") { return '""' }
    if ($Value -notmatch '[\s"]') { return $Value }
    return '"' + ($Value -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
}

$affinityMask = Parse-CpuMask -Spec $Cpus
if ($CommandLine) {
    $commandLine = $CommandLine
} else {
    if (-not $Exe) { throw "-Exe or -CommandLine is required" }
    $exePath = (Resolve-Path -LiteralPath $Exe).Path
    $commandLine = (Quote-WinArg $exePath) + " " + (($Arguments | ForEach-Object { Quote-WinArg $_ }) -join " ")
}
$directory = if ($WorkDirectory) { $WorkDirectory } else { (Get-Location).Path }

if (-not ("SeekyT1JobLauncher" -as [type])) {
    Add-Type -TypeDefinition $jobHelper -Language CSharp
}

$highPerfGuid = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"
$previousScheme = $null
if (-not $SkipPowerPlan) {
    $activeLine = (& powercfg /getactivescheme 2>$null) -join "`n"
    if ($activeLine -match '([0-9a-fA-F-]{36})') { $previousScheme = $Matches[1] }
    if ($previousScheme -and $previousScheme -ne $highPerfGuid) {
        & powercfg /setactive $highPerfGuid 2>$null
        if ($LASTEXITCODE -ne 0) { $previousScheme = $null }
    } else {
        $previousScheme = $null
    }
}

try {
    if ($Log) {
        # The command line already carries its own quoting; `cmd /c` needs only
        # the outer pair plus the redirection.
        $wrapped = 'cmd.exe /c "' + $commandLine + ' > "' + $Log + '" 2>&1"'
        $exitCode = [SeekyT1JobLauncher]::Run($wrapped, $directory, $affinityMask, $MemoryLimitBytes)
    } else {
        $exitCode = [SeekyT1JobLauncher]::Run($commandLine, $directory, $affinityMask, $MemoryLimitBytes)
    }
    exit $exitCode
} finally {
    if ($previousScheme) { & powercfg /setactive $previousScheme 2>$null }
}
