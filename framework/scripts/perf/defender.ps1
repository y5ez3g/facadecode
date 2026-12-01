# Lists what Microsoft Defender detected and reported since a given time, so a measurement run can show that
# Defender left its programs alone. Changes nothing.
# Usage: defender.ps1 [-Since <time>]   (the last 24 hours by default)
# Prints the detection history entries (Get-MpThreatDetection) and the threat events of the Defender log
# (1006, 1007, 1015, 1116-1119) since then, real-time protection, the signature version and the exclusion paths.
param([datetime] $Since = (Get-Date).AddHours(-24))
$ErrorActionPreference = 'Stop'
$detections = @(Get-MpThreatDetection | Where-Object { $_.InitialDetectionTime -ge $Since })
$events = @(Get-WinEvent -FilterHashtable @{
        LogName = 'Microsoft-Windows-Windows Defender/Operational'; StartTime = $Since; Id = 1006, 1007, 1015, 1116, 1117, 1118, 1119
    } -ErrorAction SilentlyContinue)
$status = Get-MpComputerStatus
"since: $($Since.ToString('s'))"
"detections: $($detections.Count)"
foreach ($d in $detections | Sort-Object InitialDetectionTime) {
    "  $($d.InitialDetectionTime.ToString('s')) threat $($d.ThreatID): $($d.Resources -join '; ')"
}
"threat events: $($events.Count)"
foreach ($e in $events | Sort-Object TimeCreated) {
    "  $($e.TimeCreated.ToString('s')) event $($e.Id): $(($e.Message -split "`n" | Select-Object -First 1).Trim())"
}
"real-time protection: $($status.RealTimeProtectionEnabled), signatures $($status.AntivirusSignatureVersion)"
"exclusion paths: $((Get-MpPreference).ExclusionPath -join '; ')"
