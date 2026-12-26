# Test audio files

Made for the tests in `../aac.rs`, no recordings: half a second of silence at 44.1 kHz stereo with a 1 kHz tone (level 0.61) from 0.2 s to 0.3 s, written as WAV by a script and converted with `ffmpeg -i tone.wav -c:a aac -b:a 128k` (`tone_aac.m4a`, `tone.aac`) and `-c:a alac` (`tone_alac.m4a`).
