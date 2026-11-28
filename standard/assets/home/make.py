# Draws the themes' pictures for the home pane, as SVGs, in the folder given: `python3 make.py .`, then render each
# to a PNG 640 pixels square (with resvg, say: `resvg -w 640 spangled.svg spangled.png`). The rodent's rendered in 3D
# by rodent.rs instead.
import math, sys, os
OUT = sys.argv[1]

def fade(size, inner=0.42, outer=1.0, id='f'):
    """A mask: opaque around the bottom-right corner, fading to nothing towards the top left."""
    s = size
    return f'''<defs><radialGradient id="{id}g" cx="{s}" cy="{s}" r="{s*outer}" gradientUnits="userSpaceOnUse">
<stop offset="{inner}" stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient>
<mask id="{id}" maskUnits="userSpaceOnUse" x="0" y="0" width="{s}" height="{s}"><rect width="{s}" height="{s}" fill="url(#{id}g)"/></mask></defs>'''

def svg(size, body, mask='f', inner=0.42, outer=1.0):
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">' \
        + fade(size, inner, outer) + f'<g mask="url(#{mask})">{body}</g></svg>'

def star(cx, cy, r, fill, turn=0):
    """A five-pointed star, pointing up, or turned `turn` degrees."""
    pts = []
    for i in range(10):
        a = -math.pi / 2 + i * math.pi / 5 + math.radians(turn)
        rr = r if i % 2 == 0 else r * 0.382
        pts.append(f'{cx + rr*math.cos(a):.2f},{cy + rr*math.sin(a):.2f}')
    return f'<polygon points="{" ".join(pts)}" fill="{fill}"/>'

# --- Spangled: a waving flag ---
def flag():
    S = 600
    # Big, and turned (below) about where the canton meets the stripes, which is near the middle of the picture, so
    # the flag's top-left corner is below it, and about 60% of what shows is stripes, 40% stars, as on the flag.
    W = 1400
    H = W / 1.9
    x0, y0 = 0, 0
    turn, junction = -35, (320, 340)
    def wave(x):  # vertical offset, growing away from the hoist
        t = x / W
        return 16 * W / 560 * math.sin(2 * math.pi * (t * 1.6) + 0.4) * (0.35 + t)
    def slope(x):
        return (wave(x + 1) - wave(x - 1)) / 2
    N = 80
    xs = [W * i / N for i in range(N + 1)]
    def band(ya, yb, xa=0, xb=W):
        top = [(x, ya + wave(x)) for x in xs if xa <= x <= xb]
        bot = [(x, yb + wave(x)) for x in xs if xa <= x <= xb][::-1]
        return ' '.join(f'{x0+x:.1f},{y0+y:.1f}' for x, y in top + bot)
    red, white, blue = '#B31942', '#FFFFFF', '#0A3161'
    h = H / 13
    parts = []
    for i in range(13):
        parts.append(f'<polygon points="{band(i*h, (i+1)*h + 0.6)}" fill="{red if i % 2 == 0 else white}"/>')
    cw, ch = W * 0.4, 7 * h
    parts.append(f'<polygon points="{band(0, ch, 0, cw + 0.1)}" fill="{blue}"/>')
    for row in range(9):
        cols = 6 if row % 2 == 0 else 5
        for c in range(cols):
            sx = cw * ((2 * c + 1 + (row % 2)) / 12)
            sy = ch * (row + 1) / 10
            # Each points up the flag, square to the stripes where it is, as they wave.
            tilt = math.degrees(math.atan(slope(sx)))
            parts.append(star(x0 + sx, y0 + sy + wave(sx), h * 0.36, white, tilt))
    # Light and shade, with the folds.
    for i in range(N):
        xa, xb = xs[i], xs[i + 1]
        s = slope((xa + xb) / 2)
        a = min(0.32, abs(s) * 0.55)
        colour = '#000000' if s > 0 else '#FFFFFF'
        if s <= 0:
            a *= 0.6
        pts = f'{x0+xa:.1f},{y0+wave(xa)-1:.1f} {x0+xb+0.4:.1f},{y0+wave(xb)-1:.1f} {x0+xb+0.4:.1f},{y0+H+wave(xb)+1:.1f} {x0+xa:.1f},{y0+H+wave(xa)+1:.1f}'
        parts.append(f'<polygon points="{pts}" fill="{colour}" fill-opacity="{a:.3f}"/>')
    outline = ' '.join(f'{x0+x:.1f},{y0+wave(x):.1f}' for x in xs) + ' ' + \
        ' '.join(f'{x0+x:.1f},{y0+H+wave(x):.1f}' for x in xs[::-1])
    parts.append(f'<polygon points="{outline}" fill="none" stroke="#0A3161" stroke-opacity="0.35" stroke-width="2"/>')
    place = f'translate({junction[0]} {junction[1]}) rotate({turn}) translate({-cw:.1f} {-wave(cw):.1f})'
    body = f'<g transform="{place}">' + ''.join(parts) + '</g>'
    return svg(S, body, inner=0.38)

# --- Red Envelope: 福, for good fortune ---
def fu():
    S = 600
    c = 400
    gold, deep = '#FFD028', '#8E0E14'
    body = f'''<g transform="rotate(45 {c} {c})">
<rect x="{c-190}" y="{c-190}" width="380" height="380" rx="18" fill="{deep}" stroke="{gold}" stroke-width="10"/>
<rect x="{c-166}" y="{c-166}" width="332" height="332" rx="10" fill="none" stroke="{gold}" stroke-width="3"/>
</g>
<text x="{c}" y="{c+76}" text-anchor="middle" font-family="STKaiti, Kaiti SC, Songti SC, PingFang SC" font-size="225" fill="{gold}">福</text>'''
    for (x, y) in [(c, c-262), (c-262, c), (c+262, c), (c, c+262)]:
        body += f'<circle cx="{x}" cy="{y}" r="9" fill="{gold}"/>'
    return svg(S, body, inner=0.45)

# --- Song Contest: Europe's Nobel prizes in neuroscience, framed by stars ---
PRIZES = [
    ('1906', 'Camillo Golgi · Santiago Ramón y Cajal', 'The structure of the nervous system'),
    ('1932', 'Charles Sherrington · Edgar Adrian', 'The functions of neurons'),
    ('1936', 'Henry Dale · Otto Loewi', 'Chemical transmission of nerve impulses'),
    ('1963', 'Alan Hodgkin · Andrew Huxley', 'Ionic mechanisms of the nerve cell membrane'),
    ('1967', 'Ragnar Granit', 'Physiological and chemical visual processes in the eye'),
    ('1970', 'Bernard Katz · Ulf von Euler', 'Humoral transmitters in the nerve terminals'),
    ('1986', 'Rita Levi-Montalcini', 'Growth factors'),
    ('1991', 'Erwin Neher · Bert Sakmann', 'The function of single ion channels in cells'),
    ('2000', 'Arvid Carlsson', 'Signal transduction in the nervous system'),
    ('2014', "John O'Keefe · May-Britt Moser · Edvard Moser", 'Cells that constitute a positioning system in the brain'),
]
def nobel():
    S = 600
    gold, white, pale = '#FFCC00', '#FFFFFF', '#AFC4F0'
    font = 'Avenir Next, Helvetica Neue, Helvetica, Arial'
    right = S - 24
    parts = []
    # Behind the list, faintly, the European flag's ring of twelve stars, large, with 2 o'clock on the right edge.
    r = 280
    cx, cy = S - r * math.cos(math.radians(-30)), 320
    for hour in range(1, 13):
        a = math.radians(hour * 30 - 90)
        parts.append(f'<g opacity="0.22">{star(cx + r * math.cos(a), cy + r * math.sin(a), 28, gold)}</g>')
    y = S - 30
    for year, names, title in reversed(PRIZES):
        parts.append(f'<text x="{right}" y="{y}" text-anchor="end" font-family="{font}" font-style="italic" font-size="13.5" fill="{pale}">{title}</text>')
        parts.append(f'<text x="{right}" y="{y-19}" text-anchor="end" font-family="{font}" font-size="17" fill="{white}"><tspan font-weight="700" fill="{gold}">{year}</tspan>  {names}</text>')
        y -= 48
    return svg(S, ''.join(parts), inner=0.4, outer=1.2)

for name, f in [('spangled', flag), ('red_envelope', fu), ('song_contest', nobel)]:
    open(os.path.join(OUT, name + '.svg'), 'w').write(f())
