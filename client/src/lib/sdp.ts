/**
 * Adjust the other side's call description (SDP: plain text, one setting per
 * line) before the browser uses it. It describes what they'd like to receive,
 * so changing it changes what we send them.
 */
export function tuneForVoice(sdp: string, bitrate: number): string {
  // "a=rtpmap:111 opus/48000/2": Opus, the voice codec, is number 111 here.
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

/**
 * Lines that turn on bandwidth probing. When packets get lost, Chrome sends
 * empty filler packets to find out how much the network can take. Video needs
 * that; our voice always uses the same small amount, so it's only waste, and
 * on a bad network it came to several times the voice itself.
 */
function isProbing(line: string): boolean {
  return (
    /^a=rtcp-fb:\S+ (transport-cc|goog-remb)$/.test(line) ||
    (line.startsWith('a=extmap:') && /transport-wide-cc|abs-send-time/.test(line))
  )
}
