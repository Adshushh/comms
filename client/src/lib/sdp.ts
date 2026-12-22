// changes the other side's sdp, which decides what we send them
export function tuneForVoice(sdp: string, bitrate: number): string {
  const opus = /^a=rtpmap:(\d+) opus\//im.exec(sdp)?.[1]
  const lines = sdp.split('\r\n').filter((line) => !isProbing(line))
  return lines
    .map((line) =>
      opus && line.startsWith(`a=fmtp:${opus} `) && !line.includes('maxaveragebitrate')
        ? `${line};maxaveragebitrate=${bitrate}`
        : line,
    )
    .join('\r\n')
}

// chrome sends filler packets to test the network when it sees loss.
// useless for voice and it used 5x the data
function isProbing(line: string): boolean {
  return (
    /^a=rtcp-fb:\S+ (transport-cc|goog-remb)$/.test(line) ||
    (line.startsWith('a=extmap:') && /transport-wide-cc|abs-send-time/.test(line))
  )
}
