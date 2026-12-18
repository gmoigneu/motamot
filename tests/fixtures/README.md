# Synthetic fixture

`stereo-tone.mp3` contains two seconds of generated tones (440 Hz left, 660 Hz right); it contains no speech or personal data. It is included under the repository license. To regenerate using FFmpeg with libmp3lame:

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=2' \
       -f lavfi -i 'sine=frequency=660:sample_rate=48000:duration=2' \
       -filter_complex 'amerge=inputs=2' -map_metadata -1 \
       -c:a libmp3lame -b:a 64k tests/fixtures/stereo-tone.mp3
```

Optional offline check of actual two-hour audio (the generated fixture is not shipped):

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=8000:duration=7200' \
       -c:a libmp3lame -b:a 8k /tmp/two-hour-tone.mp3
LONG_MP3_FIXTURE=/tmp/two-hour-tone.mp3 cargo test --locked chunks_two_hour_mp3_without_an_api -- --ignored --nocapture
```
