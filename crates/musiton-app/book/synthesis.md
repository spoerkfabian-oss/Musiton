# How a synthesizer works
Nearly all of them work in the same three steps.

## 1. The oscillator makes the tone
- **Sine:** pure and round. Sub bass.
- **Triangle:** soft, like a flute.
- **Square:** hollow. Old video games, clarinet.
- **Saw:** bright and full. Leads, strings, brass.

**Unison** plays several copies slightly out of tune. That makes a sound wide.

## 2. The filter takes away
!filter
A low-pass filter lets only what lies below the `Cutoff` through: turn it down and the sound becomes dark. `Resonance` stresses the edge, up to a whistle.

## 3. The envelope shapes it in time
!envelope
- `Attack`: how long until it is at full volume. Short for a pluck, long for a pad.
- `Decay`: how fast it falls after that.
- `Sustain`: how loud it stays while you hold the key.
- `Release`: how long it rings on afterwards.

## Three sounds to build
- **Bass:** saw, filter nearly closed, attack 0, short release, one voice.
- **Pluck:** saw, no sustain, short decay, the filter closes with it.
- **Pad:** two saws slightly out of tune, attack and release over half a second, filter half open, then reverb.

## Movement
A sound that never changes gets tiring. Let something move slowly: the filter, the volume, the position.

-> automation
-> instruments
