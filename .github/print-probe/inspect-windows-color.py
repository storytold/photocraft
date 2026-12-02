"""Verify disposable Windows capture geometry, color patches and fine line pattern."""

import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
rasters = pathlib.Path(sys.argv[2])
resolution = 300
for case in ['driver-srgb', 'application-srgb', 'unmanaged-srgb']:
    data = json.loads((root / f'{case}.json').read_text(encoding='utf-8-sig'))
    assert data['savedDriverSettings'] and data['profile'] == 'srgb', data
    result = data['result']
    assert result['sent'] and result['pdf'] is None and result['command'] is None, result
    pdf = root / f'{case}.pdf'
    info = subprocess.check_output(['pdfinfo', str(pdf)], text=True)
    assert re.search(r'^Pages: +1$', info, re.M), info
    assert re.search(r'^Page size: +612 x 792 pts', info, re.M), info
    prefix = rasters / case
    subprocess.run(['pdftoppm', '-r', str(resolution), '-singlefile', str(pdf), str(prefix)], check=True)
    magic, dims, max_value, pixels = prefix.with_suffix('.ppm').read_bytes().split(b'\n', 3)
    width, height = map(int, dims.split())
    assert (magic, width, height, max_value) == (b'P6', 2550, 3300, b'255')
    x, y, w, h = result['imageRect']
    assert abs(w - 144) < 0.1 and abs(h - 144) < 0.1, result['imageRect']
    left = round(x * resolution / 72)
    top = round((792 - y - h) * resolution / 72)

    def pixel(x, y):
        offset = ((top + y) * width + left + x) * 3
        return tuple(pixels[offset:offset + 3])

    red, blue = pixel(150, 150), pixel(450, 150)
    assert red[0] - max(red[1:]) > 50 and blue[2] - max(blue[:2]) > 50, (case, red, blue)
    line = [sum(pixel(x, 480)) < 384 for x in range(90, 510)]
    transitions = sum(a != b for a, b in zip(line, line[1:]))
    assert transitions > 80, (case, transitions)
    print(f'{case}: 1 Letter page, swatches RGB{red} and RGB{blue}, {transitions} fine-line transitions')

control = json.loads((root / 'p3.json').read_text(encoding='utf-8-sig'))
assert control['savedDriverSettings'] and control['profile'] == 'display-p3', control
assert 'requires PDF printing' in control['nativeRefusal'] and not control['pdf']['sent'], control
assert b'/ICCBased' in (root / 'display-p3-app-export.pdf').read_bytes()
print('display-p3: saved native settings refused, exported PDF retains an embedded ICC profile')
