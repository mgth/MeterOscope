<#
.SYNOPSIS
  Fails unless a program carries the product name and product version that SignPath
  constrains it to (SIGNING.md): 'MeterOscope' and the release's version.

.EXAMPLE
  installer\Test-ProductVersion.ps1 -Path target\release\meteroscope.exe -Version 1.2.0
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$Version
)

$ErrorActionPreference = 'Stop'

$file = Get-Item -LiteralPath $Path
$info = $file.VersionInfo
if ($info.ProductName -cne 'MeterOscope') {
    throw "$($file.Name) ProductName is '$($info.ProductName)', expected 'MeterOscope'"
}
if ($info.ProductVersion -cne $Version) {
    throw "$($file.Name) ProductVersion is '$($info.ProductVersion)', expected '$Version'"
}
"$($file.Name): '$($info.ProductName)' '$($info.ProductVersion)'"
