# notvm's helper for Windows: run it in PowerShell. It shares the clipboard with your Mac, puts files and folders dropped on the
# machine's window into Downloads, and sends the Mac what you put into the "To Mac" folder on the desktop. Closing the
# window stops it.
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
while ($true) {
    try {
        $reply = Invoke-WebRequest -UseBasicParsing -Uri "$base/clipboard" -Headers $ours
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
