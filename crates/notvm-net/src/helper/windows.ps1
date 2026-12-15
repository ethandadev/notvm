# notvm's helper for Windows. It shares the clipboard with your Mac, puts files and folders dropped on the machine's
# window into Downloads, and sends the Mac what you put into the "To Mac" folder on the desktop.
#
#   irm http://@ADDRESS@/windows.ps1 | iex                                     run it now; closing the window stops it
#   $NotvmMode = 'install'; irm http://@ADDRESS@/windows.ps1 | iex             keep it: it then starts when you sign in
#   $NotvmMode = 'uninstall'; irm http://@ADDRESS@/windows.ps1 | iex           undo `install`, leaving nothing behind
#
# `install` adds only these, for your account alone (no administrator needed), and `uninstall` removes exactly these:
#   %LOCALAPPDATA%\notvm\helper.ps1                                            a copy of this script
#   HKCU:\Software\Microsoft\Windows\CurrentVersion\Run, the value notvm-helper   starts it when you sign in
# If the machine was started with printing on, `install` also adds the Mac's printer (a PDF saved on the Mac and opened
# in Preview, or a printer of the Mac's, as the machine's printing was set up), and `uninstall` removes it again; that
# may need an administrator's PowerShell. Set $NotvmDryRun = 1 first to see what a mode would do without doing it,
# $NotvmNoStart = 1 to leave out starting or stopping anything, and $NotvmNoPrinter = 1 to leave the printer alone. Saved as a file, it takes the same as words: .\windows.ps1 install -DryRun
$base = 'http://@ADDRESS@'
$mode = 'run'
$dry = [bool]$NotvmDryRun
$noStart = [bool]$NotvmNoStart
$noPrinter = [bool]$NotvmNoPrinter
foreach ($word in (@($args) + @($NotvmMode))) {
    switch ($word) {
        { $_ -in 'run', 'install', 'uninstall' } { $mode = $word }
        { $_ -in '-DryRun', '--dry-run' } { $dry = $true }
        { $_ -in '-NoStart', '--no-start' } { $noStart = $true }
        { $_ -in '-NoPrinter', '--no-printer' } { $noPrinter = $true }
        { -not $_ } { }
        default { Write-Host "notvm: unknown word: $word (install, uninstall, -DryRun, -NoStart, -NoPrinter)"; return }
    }
}

# Where `install` puts things.
$localData = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $HOME 'AppData/Local' }
$dataDir = Join-Path $localData 'notvm'
$installed = Join-Path $dataDir 'helper.ps1'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$runName = 'notvm-helper'
$runCommand = 'powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File "' + $installed + '"'
# The printer: where the Mac offers it, and the note of the names `install` added.
$gateway = ($base -replace '^http://', '') -replace ':\d+$', ''
$printerUrl = "http://${gateway}:631/ipp/print"
$printerNote = Join-Path $dataDir 'printer.txt'
$userDesktop = [Environment]::GetFolderPath('Desktop')
$outboxName = 'To Mac'

# Do what the block says, or with -DryRun only say it.
function Act($what, [scriptblock]$do) {
    if ($dry) { Write-Host "notvm: would $what" } else { & $do }
}

# Remove a folder if nothing is in it.
function DropEmpty($folder) {
    if (-not (Test-Path -LiteralPath $folder)) { return }
    Act "remove $folder if it is empty" {
        if (-not (Get-ChildItem -LiteralPath $folder -Force)) { Remove-Item -LiteralPath $folder }
    }
}

# Running helpers that were started from the installed copy.
function Running {
    if (-not (Get-Command Get-CimInstance -ErrorAction SilentlyContinue)) { return }
    Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($installed) -and $_.ProcessId -ne $PID }
}

# Whether the Mac is offering printing: its printing server answers a plain request in its own way.
function OffersPrinting {
    try {
        $request = [Net.WebRequest]::Create("http://${gateway}:631/")
        $request.Timeout = 3000
        $response = $request.GetResponse()
    } catch [Net.WebException] {
        $response = $_.Exception.Response
    } catch {
        return $false
    }
    [bool]($response -and $response.ContentType -like 'application/ipp*')
}

function AddPrinter {
    if ($dry) { Write-Host "notvm: would add the printer at $printerUrl, if the Mac is offering one"; return }
    if (-not (OffersPrinting)) {
        Write-Host 'notvm: no printer added: the Mac is not offering one (turn printing on for this machine)'
        return
    }
    try {
        $before = @(Get-Printer | ForEach-Object { $_.Name })
        Add-Printer -IppURL $printerUrl -ErrorAction Stop
        $added = @(Get-Printer | ForEach-Object { $_.Name } | Where-Object { $before -notcontains $_ })
        New-Item -ItemType Directory -Force $dataDir | Out-Null
        Set-Content -LiteralPath $printerNote -Value $added
        Write-Host "notvm: added the printer $($added -join ', ')"
    } catch {
        Write-Host "notvm: could not add the printer (it may need an administrator's PowerShell): Add-Printer -IppURL $printerUrl"
    }
}

function DropPrinter {
    if (-not (Test-Path -LiteralPath $printerNote)) { return }
    foreach ($name in @(Get-Content -LiteralPath $printerNote)) {
        if (-not $name) { continue }
        Act "remove the printer $name" { Remove-Printer -Name $name -ErrorAction SilentlyContinue }
    }
    Act "remove $printerNote" { Remove-Item -LiteralPath $printerNote -Force }
}

function Install {
    Act "write a copy of the script to $installed" {
        New-Item -ItemType Directory -Force $dataDir | Out-Null
        if ($PSCommandPath) {
            Copy-Item -LiteralPath $PSCommandPath -Destination "$installed.new" -Force
        } else {
            $ProgressPreference = 'SilentlyContinue'
            Invoke-WebRequest -UseBasicParsing -Uri "$base/windows.ps1" -OutFile "$installed.new"
        }
        Move-Item -LiteralPath "$installed.new" -Destination $installed -Force
    }
    Act "set $runKey $runName to: $runCommand" {
        New-ItemProperty -Path $runKey -Name $runName -Value $runCommand -PropertyType String -Force | Out-Null
    }
    if (-not $noStart) {
        Act 'start it now (two never run at once)' {
            Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$installed`""
        }
    }
    if (-not $noPrinter) { AddPrinter }
    Write-Host "notvm: installed. To undo it: `$NotvmMode = 'uninstall'; irm $base/windows.ps1 | iex"
}

function Uninstall {
    if (-not $noStart) {
        foreach ($other in @(Running)) { Act "stop process $($other.ProcessId)" { Stop-Process -Id $other.ProcessId -Force } }
    }
    if (-not $noPrinter) { DropPrinter }
    if (Get-ItemProperty -Path $runKey -Name $runName -ErrorAction SilentlyContinue) {
        Act "remove $runKey $runName" { Remove-ItemProperty -Path $runKey -Name $runName }
    }
    if (Test-Path -LiteralPath $installed) { Act "remove $installed" { Remove-Item -LiteralPath $installed -Force } }
    DropEmpty $dataDir
    DropEmpty (Join-Path (Join-Path $userDesktop $outboxName) 'Sent')
    DropEmpty (Join-Path $userDesktop $outboxName)
    Write-Host 'notvm: uninstalled. Files in Downloads and in the To Mac folder, if it has any, are yours and stay.'
}

function Run {
    # One at a time, whoever started it.
    $mutex = New-Object Threading.Mutex($false, 'Local\notvm-helper')
    if (-not $mutex.WaitOne(0)) { Write-Host 'notvm: already running'; return }
    $base = 'http://@ADDRESS@'
    $ours = @{ 'X-Notvm' = '1' }
    $ProgressPreference = 'SilentlyContinue'
    $downloads = Join-Path $env:USERPROFILE 'Downloads'
    $outbox = Join-Path ([Environment]::GetFolderPath('Desktop')) 'To Mac'
    $sent = Join-Path $outbox 'Sent'
    New-Item -ItemType Directory -Force $downloads, $sent | Out-Null
    
    # A name in the folder like this one that no file has yet.
    function Unused($folder, $name) {
        $candidate = Join-Path $folder $name
        $number = 2
        while (Test-Path -LiteralPath $candidate) {
            $candidate = Join-Path $folder "$number $name"
            $number++
        }
        $candidate
    }
    
    Write-Host "notvm: sharing with your Mac. Put files for the Mac in: $outbox"
    Write-Host 'notvm: close this window to stop.'
    # What is already here is not sent, so starting this never replaces what the Mac has copied.
    $last = [string](Get-Clipboard -Raw) -replace "`r`n", "`n"
    # The Mac's count of what was copied: it answers at once, and with nothing, when nothing was copied since.
    $since = 'none'
    while ($true) {
        try {
            $reply = Invoke-WebRequest -UseBasicParsing -Uri "$base/clipboard" -Headers @{ 'X-Notvm' = '1'; 'X-Since' = $since }
            $count = [string]$reply.Headers['X-Change']
            if ($count) { $since = $count }
            $mac = [Text.Encoding]::UTF8.GetString($reply.RawContentStream.ToArray())
            if ($mac -and $mac -cne $last) {
                Set-Clipboard -Value $mac
                $last = $mac
            } else {
                $here = [string](Get-Clipboard -Raw) -replace "`r`n", "`n"
                if ($here -and $here -cne $last) {
                    Invoke-WebRequest -UseBasicParsing -Uri "$base/clipboard" -Method Post -Headers $ours -ContentType 'text/plain; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($here)) | Out-Null
                    $last = $here
                }
            }
        } catch { }
        try {
            $reply = Invoke-WebRequest -UseBasicParsing -Uri "$base/files" -Headers $ours
            $list = [Text.Encoding]::UTF8.GetString($reply.RawContentStream.ToArray())
            foreach ($line in $list -split "`n") {
                if (-not $line) { continue }
                $id, $size, $name, $kind = $line -split "`t", 4
                $name = $name -replace '[<>:"/\\|?*]', '_'
                $target = Unused $downloads $name
                if ($kind -eq 'folder') {
                    # A folder comes as a zip of what is in it.
                    $zip = Join-Path $env:TEMP "notvm-$id.zip"
                    Invoke-WebRequest -UseBasicParsing -Uri "$base/files/$id" -Headers $ours -OutFile $zip
                    Expand-Archive -LiteralPath $zip -DestinationPath $target
                    Remove-Item -LiteralPath $zip
                } else {
                    Invoke-WebRequest -UseBasicParsing -Uri "$base/files/$id" -Headers $ours -OutFile "$target.part"
                    Move-Item -LiteralPath "$target.part" -Destination $target
                }
                Invoke-WebRequest -UseBasicParsing -Uri "$base/done/$id" -Method Post -Headers $ours | Out-Null
                Write-Host "notvm: received $target"
            }
        } catch { }
        foreach ($file in Get-ChildItem -LiteralPath $outbox -File) {
            try {
                # One that is still being copied here cannot be opened by us alone.
                [IO.File]::Open($file.FullName, 'Open', 'Read', 'None').Close()
                $hex = -join ([Text.Encoding]::UTF8.GetBytes($file.Name) | ForEach-Object { $_.ToString('x2') })
                Invoke-WebRequest -UseBasicParsing -Uri "$base/send" -Method Put -Headers @{ 'X-Notvm' = '1'; 'X-Name-Hex' = $hex } -InFile $file.FullName | Out-Null
                Move-Item -LiteralPath $file.FullName -Destination (Unused $sent $file.Name)
                Write-Host "notvm: sent $($file.Name)"
            } catch { }
        }
        Start-Sleep -Milliseconds 800
    }
}

switch ($mode) {
    'install' { Install }
    'uninstall' { Uninstall }
    default { Run }
}
