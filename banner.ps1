param(
    [string]$Subtitle = 'Developed by dddvdd3'
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$map = @{
    '#' = [char]0x2588
    '[' = [char]0x2554
    '=' = [char]0x2550
    ']' = [char]0x2557
    '|' = [char]0x2551
    '{' = [char]0x255A
    '}' = [char]0x255D
}

function Show-Art([string]$pattern, [ConsoleColor]$color) {
    $sb = New-Object System.Text.StringBuilder
    foreach ($ch in $pattern.ToCharArray()) {
        if ($map.ContainsKey([string]$ch)) { [void]$sb.Append($map[[string]$ch]) }
        else { [void]$sb.Append($ch) }
    }
    Write-Host $sb.ToString() -ForegroundColor $color
}

Show-Art '    ######] ##]   ##]######]  ######] #######]########]' Cyan
Show-Art '    ##[==##]##|   ##|##[==##]##[====} ##[====}{==##[==}' Cyan
Show-Art '    ######[}##|   ##|##|  ##|##|  ###]#####]     ##|'    Cyan
Show-Art '    ##[==##]##|   ##|##|  ##|##|   ##|##[==}     ##|'    Cyan
Show-Art '    ######[}{######[}######[}{######[}#######]   ##|'    Cyan
Show-Art '    {=====}  {=====} {=====}  {=====} {======}   {=}'    Cyan
Write-Host ''

$tl  = [char]0x250C
$hl  = [char]0x2500
$tr  = [char]0x2510
$vl  = [char]0x2502
$bl  = [char]0x2514
$br  = [char]0x2518
$bar = ([string][char]0x2550) * 56

$url     = 'https://github.com/dddvdd'
$padLen  = [Math]::Max(0, [Math]::Floor((56 - $Subtitle.Length) / 2))
$subLine = (' ' * (4 + $padLen)) + $Subtitle
$urlPad  = [Math]::Max(0, [Math]::Floor((56 - $url.Length) / 2))
$urlLine = (' ' * (4 + $urlPad)) + $url

Write-Host ('                 ' + $tl + ([string]$hl * 31) + $tr) -ForegroundColor White
Write-Host ('                 ' + $vl + '     M O N I T O R I N G       ' + $vl) -ForegroundColor White
Write-Host ('                 ' + $bl + ([string]$hl * 31) + $br) -ForegroundColor White
Write-Host ''
Write-Host ('    ' + $bar) -ForegroundColor DarkGray
Write-Host $subLine -ForegroundColor Yellow
Write-Host $urlLine -ForegroundColor Gray
Write-Host ('    ' + $bar) -ForegroundColor DarkGray
Write-Host ''
