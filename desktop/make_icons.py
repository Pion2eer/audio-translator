"""Draws the app and tray icons: a caption box with two lines, the lower one (the translation) in colour."""
from PIL import Image, ImageDraw
import os
D = os.path.join(os.path.dirname(os.path.abspath(__file__)), "src-tauri", "icons")
S = 1024
def icon(line, box=(24, 60, 66), dot=None, pad=0.04):
    im = Image.new("RGBA", (S, S)); d = ImageDraw.Draw(im); p = int(S * pad)
    d.rounded_rectangle((p, int(S * .14), S - p, int(S * .80)), int(S * .17), fill=box)
    d.polygon([(int(S * .24), int(S * .76)), (int(S * .24), int(S * .96)), (int(S * .46), int(S * .76))], fill=box)
    for y, x1, c in ((.33, .62, (222, 236, 236)), (.54, .80, line)):
        d.rounded_rectangle((int(S * .18), int(S * y), int(S * x1), int(S * (y + .115))), int(S * .057), fill=c)
    if dot:
        d.ellipse((int(S * .60), int(S * .58), S - 1, S - 1 - int(S * .02)), fill=(0, 0, 0, 0))
        d.ellipse((int(S * .65), int(S * .63), S - 1, int(S * .98)), fill=dot)
    return im
amber = (255, 190, 92)
app = icon(amber)
for n, s in (("32x32", 32), ("128x128", 128), ("icon", 512)): app.resize((s, s), Image.LANCZOS).save(f"{D}/{n}.png")
app.resize((256, 256), Image.LANCZOS).save(f"{D}/icon.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
for n, im in (("off", icon((150, 165, 168), (70, 84, 88), pad=0)), ("on", icon(amber, (20, 92, 98), (62, 207, 120), 0)), ("paused", icon((190, 200, 202), (70, 84, 88), (255, 190, 92), 0)), ("problem", icon((190, 200, 202), (70, 84, 88), (235, 80, 70), 0))):
    im.resize((64, 64), Image.LANCZOS).save(f"{D}/tray-{n}.png")
