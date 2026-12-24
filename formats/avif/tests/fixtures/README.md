# AVIF fixtures

- `avif-*.avif`, `unsupported-*.avif` and `avif-*.raw`: made by `../../fixtures.sh`, all from generated pictures. None is a real photo.
- `av1-*.obu`: random AV1 pictures that use what encoders rarely write (deltas of the quantizer and of the loop filter, segments, matrices, uneven tiles, upscaling, film grain, 12 bits), and `av1-*.yuv`, their samples as libdav1d 1.1.0 decodes them in ffmpeg 6.0, little-endian above 8 bits. They were made once by a program that is not in the repository: a copy of this decoder whose arithmetic decoder makes up the values and encodes them. libdav1d was the only judge of what they hold.
