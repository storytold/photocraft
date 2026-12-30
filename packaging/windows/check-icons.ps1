<#
.SYNOPSIS
  Check MSI icon references without building or installing Photo Solver.

.DESCRIPTION
  Shortcuts must be plain (not advertised) and use the target exe's embedded icon, so a copy
  on the desktop or taskbar survives an update. ARPPRODUCTICON must name an Icon element.
#>
param(
  [string] $WxsPath = (Join-Path $PSScriptRoot 'photocraft.wxs')
)
$ErrorActionPreference = 'Stop'
[xml] $Wxs = Get-Content -LiteralPath $WxsPath -Raw
$Ns = [Xml.XmlNamespaceManager]::new($Wxs.NameTable)
$Ns.AddNamespace('w', 'http://wixtoolset.org/schemas/v4/wxs')
$Icons = @{}
foreach ($icon in $Wxs.SelectNodes('//w:Icon', $Ns)) {
  $Icons[$icon.GetAttribute('Id')] = $icon
}

# Shortcuts are plain links to the exe and show its embedded icon. An advertised shortcut, or one
# with an Icon-table icon, depends on %WINDIR%\Installer\{ProductCode}; every update is a major
# upgrade with a new ProductCode, so a desktop or taskbar copy of it stops opening after an update.
foreach ($shortcut in $Wxs.SelectNodes('//w:Shortcut', $Ns)) {
  $id = $shortcut.GetAttribute('Id')
  if ($shortcut.GetAttribute('Advertise') -eq 'yes') {
    throw "Shortcut '$id' must not be advertised: copies of it stop working after an update."
  }
  if ($shortcut.HasAttribute('Icon')) {
    throw "Shortcut '$id' must use its target's embedded icon, not Icon '$($shortcut.GetAttribute('Icon'))' from the MSI Icon table."
  }
}

$arpIcon = $Wxs.SelectSingleNode('//w:Property[@Id="ARPPRODUCTICON"]', $Ns)
if ($arpIcon -and -not $Icons.ContainsKey($arpIcon.GetAttribute('Value'))) {
  throw "ARPPRODUCTICON references missing icon '$($arpIcon.GetAttribute('Value'))'."
}
Write-Output 'Windows shortcut icon references ok'
