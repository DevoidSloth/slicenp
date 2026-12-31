# Layout of the macOS disk image, for dmgbuild. Run from app/src-tauri:
#   dmgbuild -s dmg/settings.py -D app=path/to/SliceNP.app SliceNP out.dmg
# background.png and background@2x.png are renders of background.svg in Inter.
import os

app = defines["app"]  # noqa: F821
name = os.path.basename(app)

format = "ULFO"
filesystem = "HFS+"
files = [app]
symlinks = {"Applications": "/Applications"}
# No hide_extensions: it writes Finder data onto the app, which breaks its code signature.
icon = "icons/icon.icns"

background = "dmg/background.png"
window_rect = ((200, 160), (660, 448))  # The title bar takes 28 of the height.
default_view = "icon-view"
show_status_bar = show_tab_view = show_toolbar = show_pathbar = show_sidebar = False
icon_size = 128
text_size = 13
icon_locations = {name: (170, 190), "Applications": (490, 190)}
