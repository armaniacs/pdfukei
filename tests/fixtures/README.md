# Redaction test fixtures

`redact_gray.jpg` (100x40, grayscale, 4:4:4) and `redact_color_420.jpg`
(100x40, RGB, 4:2:0) were generated with Pillow 11.3.0:

```python
from PIL import Image

W, H = 100, 40
img = Image.new("L", (W, H), 200)
px = img.load()
for y in range(H):
    for x in range(W):
        if x < 50:
            px[x, y] = 220 if (x // 10) % 2 == 0 else 60
        else:
            px[x, y] = 160
            if 60 <= x < 85 and 10 <= y < 30:
                px[x, y] = 10
img.save("tests/fixtures/redact_gray.jpg", "JPEG", quality=90, subsampling=0)

color = Image.new("RGB", (W, H), (0, 0, 0))
cp = color.load()
for y in range(H):
    for x in range(W):
        if x < 50:
            cp[x, y] = (220 if (x // 10) % 2 == 0 else 80, 20, 20)
        else:
            cp[x, y] = (0, 0, 200) if not (60 <= x < 90 and 5 <= y < 35) else (0, 220, 0)
color.save("tests/fixtures/redact_color_420.jpg", "JPEG", quality=90, subsampling=2)
```
