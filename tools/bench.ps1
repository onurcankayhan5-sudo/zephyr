<#
 Zephyr vs Chrome/Edge ölçümü (Windows PowerShell). Aynı 20 siteyi her tarayıcıda aç, 60 sn bekle, sonra:
   .\bench.ps1 -Name chrome -IdleSeconds 30
   .\bench.ps1 -Name zephyr -IdleSeconds 30
 Çıktı: toplam ÖZEL çalışma belleği (MB), süreç sayısı, boşta ortalama CPU (%).
 Not: "Working Set - Private" paylaşılan DLL sayfalarını saymaz; tarayıcılar arası adil karşılaştırma budur.
#>
param([Parameter(Mandatory)][string]$Name, [int]$IdleSeconds = 30)
$procs = Get-Process -Name $Name -ErrorAction SilentlyContinue
if (-not $procs) { Write-Error "Süreç yok: $Name"; exit 1 }
$mem = (Get-Counter "\Process($Name*)\Working Set - Private").CounterSamples | Measure-Object CookedValue -Sum
$cpu = Get-Counter "\Process($Name*)\% Processor Time" -SampleInterval 1 -MaxSamples $IdleSeconds
$perSample = $cpu | ForEach-Object { ($_.CounterSamples | Measure-Object CookedValue -Sum).Sum }
$cores = (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors
[pscustomobject]@{
  Browser      = $Name
  Processes    = $procs.Count
  PrivateWS_MB = [math]::Round($mem.Sum / 1MB, 1)
  IdleCPU_Pct  = [math]::Round((($perSample | Measure-Object -Average).Average) / $cores, 2)
} | Format-List
