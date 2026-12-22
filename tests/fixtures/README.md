# Synthetic fixture

`stereo-tone.mp3` contains two seconds of generated tones (440 Hz left, 660 Hz right); it contains no speech or personal data. It is included under the repository license. To regenerate using FFmpeg with libmp3lame:

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=2' \
       -f lavfi -i 'sine=frequency=660:sample_rate=48000:duration=2' \
       -filter_complex 'amerge=inputs=2' -map_metadata -1 \
       -c:a libmp3lame -b:a 64k tests/fixtures/stereo-tone.mp3
```

`mono-tone.mp3` contains four seconds of a generated tone. Its MPEG-2 frames
exercise decoder warm-up at chunk boundaries. To regenerate:

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=16000:duration=4' \
       -map_metadata -1 -c:a libmp3lame -b:a 32k tests/fixtures/mono-tone.mp3
```

Optional offline check of a generated 54 MB recording with a 75-minute duration:

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=16000:duration=4499' \
       -c:a libmp3lame -b:a 96k /tmp/motamot-54mb.mp3
LONG_MP3_FIXTURE=/tmp/motamot-54mb.mp3 cargo test --locked splits_large_mp3_into_three_uploads -- --ignored
```
