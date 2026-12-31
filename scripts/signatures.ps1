# Stops unless Windows knows every program in the folder as signed by CLB, with a time stamp.
param([Parameter(Mandatory)] [string] $folder)
$programs = Get-ChildItem -LiteralPath $folder -Filter *.exe -Recurse -ErrorAction Stop
if (!$programs) { throw 'No programs.' }
foreach ($program in $programs) {
  $signature = Get-AuthenticodeSignature -LiteralPath $program.FullName -ErrorAction Stop
  $who = $signature.SignerCertificate.Subject
  if ($signature.Status -ne 'Valid') { throw "$($program.Name): $($signature.Status), $($signature.StatusMessage)" }
  if ($who -notlike 'CN=CLB Engineering Corporation,*') { throw "$($program.Name) is signed by $who" }
  if (!$signature.TimeStamperCertificate) { throw "$($program.Name) has no time stamp." }
  "$($program.Name): $who"
}
