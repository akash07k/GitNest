$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'desktop_audio.ps1')

$rate = 44100
$toneSamples = [int]($rate * 0.15)
$gapSamples = [int]($rate * 0.10)
foreach ($kind in @('Start', 'End')) {
    $wave = [byte[]](New-DesktopCueWave $kind)
    $count = 3 * $toneSamples + 2 * $gapSamples
    if ([Text.Encoding]::ASCII.GetString($wave, 0, 4) -ne 'RIFF' -or
        [Text.Encoding]::ASCII.GetString($wave, 8, 4) -ne 'WAVE' -or
        [BitConverter]::ToInt32($wave, 24) -ne $rate -or
        [BitConverter]::ToInt32($wave, 40) -ne 2 * $count -or
        $wave.Length -ne 44 + 2 * $count) {
        throw "$kind cue is not the expected PCM wave."
    }
    for ($tone = 0; $tone -lt 3; $tone++) {
        $offset = $tone * ($toneSamples + $gapSamples)
        $crossings = 0
        $previous = [int16]0
        for ($i = 0; $i -lt $toneSamples; $i++) {
            $sample = [BitConverter]::ToInt16($wave, 44 + 2 * ($offset + $i))
            if ($sample -gt 0 -and $previous -le 0) { $crossings++ }
            $previous = $sample
        }
        $expected = if ($kind -eq 'Start') { 180 } else { 67.5 }
        if ([Math]::Abs($crossings - $expected) -gt 2) {
            throw "$kind cue $tone has unexpected frequency: $crossings cycles."
        }
        if ($tone -lt 2) {
            for ($i = 0; $i -lt $gapSamples; $i++) {
                if ([BitConverter]::ToInt16($wave, 44 + 2 * ($offset + $toneSamples + $i)) -ne 0) {
                    throw "$kind cue gap is not silent."
                }
            }
        }
    }
}
Write-Output 'Both desktop cues contain three correctly pitched tones with silent gaps.'
