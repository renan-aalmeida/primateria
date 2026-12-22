# HEIC fixtures

- `heic-*.heic`, `unsupported-*.heic` and `heic-*.raw`: made by `../../fixtures.sh`, all from generated pictures. None is a real photo.
- `hevc-*.hevc`: random HEVC pictures that use what encoders rarely write (raw and lossless blocks, scaling lists, tiles, wavefronts, dependent slices, 10 and 12 bits, grey), and `hevc-*.yuv`, their samples as ffmpeg 6.0 decodes them, little-endian above 8 bits. They were made once by a program that is not in the repository: a copy of this decoder whose arithmetic decoder makes up the values and encodes them. ffmpeg was the only judge of what they hold.
