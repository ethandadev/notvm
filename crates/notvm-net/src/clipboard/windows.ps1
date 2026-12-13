# notvm's clipboard for Windows: run it in PowerShell. Closing the window stops it.
$url = 'http://@ADDRESS@/clipboard'
$ours = @{ 'X-Notvm' = '1' }
# What is already here is not sent, so starting this never replaces what the Mac has copied.
$last = [string](Get-Clipboard -Raw) -replace "`r`n", "`n"
Write-Host 'notvm: sharing the clipboard with your Mac. Close this window to stop.'
while ($true) {
    try {
        $reply = Invoke-WebRequest -UseBasicParsing -Uri $url -Headers $ours
        $mac = [Text.Encoding]::UTF8.GetString($reply.RawContentStream.ToArray())
        if ($mac -and $mac -cne $last) {
            Set-Clipboard -Value $mac
            $last = $mac
        } else {
            $here = [string](Get-Clipboard -Raw) -replace "`r`n", "`n"
            if ($here -and $here -cne $last) {
                Invoke-WebRequest -UseBasicParsing -Uri $url -Method Post -Headers $ours -ContentType 'text/plain; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($here)) | Out-Null
                $last = $here
            }
        }
    } catch { }
    Start-Sleep -Milliseconds 800
}
