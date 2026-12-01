function New-DesktopCueWave {
    param([ValidateSet('Start', 'End')][string]$Kind)

    $frequency = if ($Kind -eq 'Start') { 1200 } else { 450 }
    $rate = 44100
    $toneSamples = [int]($rate * 0.15)
    $gapSamples = [int]($rate * 0.10)
    $count = 3 * $toneSamples + 2 * $gapSamples
    $stream = [IO.MemoryStream]::new()
    $writer = [IO.BinaryWriter]::new($stream)
    try {
        $writer.Write([Text.Encoding]::ASCII.GetBytes('RIFF'))
        $writer.Write([int](36 + 2 * $count))
        $writer.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
        $writer.Write([int]16)
        $writer.Write([int16]1)
        $writer.Write([int16]1)
        $writer.Write([int]$rate)
        $writer.Write([int]($rate * 2))
        $writer.Write([int16]2)
        $writer.Write([int16]16)
        $writer.Write([Text.Encoding]::ASCII.GetBytes('data'))
        $writer.Write([int](2 * $count))
        for ($i = 0; $i -lt $count; $i++) {
            $position = $i % ($toneSamples + $gapSamples)
            $sample = if ($position -lt $toneSamples) {
                [int16](24000 * [Math]::Sin(2 * [Math]::PI * $frequency * $i / $rate))
            } else {
                [int16]0
            }
            $writer.Write($sample)
        }
        $writer.Flush()
        return ,$stream.ToArray()
    }
    finally {
        $writer.Dispose()
        $stream.Dispose()
    }
}

function Play-DesktopCue {
    param([ValidateSet('Start', 'End')][string]$Kind)

    Add-Type -AssemblyName System.Windows.Extensions -ErrorAction Stop
    $stream = [IO.MemoryStream]::new([byte[]](New-DesktopCueWave $Kind))
    $player = [System.Media.SoundPlayer]::new($stream)
    try { $player.PlaySync() }
    finally { $player.Dispose(); $stream.Dispose() }
}
