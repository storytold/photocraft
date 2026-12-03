$ErrorActionPreference = 'Stop'
. ./.github/print-probe/windows-local-port.ps1

Start-Service Spooler
$driver = 'Microsoft Print To PDF'
if (!(Get-PrinterDriver -Name $driver -ErrorAction SilentlyContinue)) { Add-PrinterDriver -Name $driver }
$out = New-Item -ItemType Directory -Path windows-color-evidence
$port = Join-Path $out.FullName 'incoming.pdf'
$queue = "PhotoCraft QA file $env:GITHUB_RUN_ID-$env:GITHUB_RUN_ATTEMPT"
$binary = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/windows_print_color_qa.exe'

Add-PrinterPort -Name $port
try {
    Add-Printer -Name $queue -DriverName $driver -PortName $port
    try {
        Set-PrintConfiguration -PrinterName $queue -PaperSize Letter
        foreach ($case in 'driver-srgb','application-srgb','unmanaged-srgb','p3') {
            if (Test-Path -LiteralPath $port) { throw 'Output from previous job is still present' }
            $diagnostics = Join-Path $out.FullName "$case.stderr.txt"
            & $binary $case $queue $out.FullName 2> $diagnostics | Tee-Object -FilePath (Join-Path $out.FullName "$case.json")
            if ($LASTEXITCODE) {
                Get-Content -LiteralPath $diagnostics
                throw "PhotoCraft print command failed for $case"
            }
            if ($case -eq 'p3') {
                if (Test-Path -LiteralPath $port) { throw 'The PDF-only profile unexpectedly sent a job' }
                continue
            }
            $deadline = [DateTime]::UtcNow.AddSeconds(50)
            $complete = $false
            while ([DateTime]::UtcNow -lt $deadline) {
                try {
                    $bytes = [IO.File]::ReadAllBytes($port)
                    $n = [Math]::Min(40, $bytes.Length)
                    if ($n -gt 0 -and [Text.Encoding]::ASCII.GetString($bytes, $bytes.Length - $n, $n).TrimEnd().EndsWith('%%EOF')) {
                        Move-Item -LiteralPath $port -Destination (Join-Path $out.FullName "$case.pdf")
                        $complete = $true
                        break
                    }
                } catch [IO.IOException] {}
                Start-Sleep -Milliseconds 250
            }
            if (!$complete) { throw "No complete PDF was captured for $case" }
        }
    } finally { Remove-Printer -Name $queue }
} finally { Remove-CaptureLocalPort -Name $port }
