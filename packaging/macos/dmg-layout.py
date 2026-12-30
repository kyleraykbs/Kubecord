"""Writes dmg-layout: how the disk image's window looks in the Finder.

Needs the Python package ds-store. Run again only to change the look.
"""
import sys
from ds_store import DSStore

with DSStore.open(sys.argv[1], "w+") as store:
    store["."]["bwsp"] = {
        "ShowStatusBar": False, "ShowToolbar": False, "ShowTabView": False, "ShowPathbar": False,
        "ShowSidebar": False, "ContainerShowSidebar": False, "SidebarWidth": 0,
        "WindowBounds": "{{200, 200}, {560, 360}}",
    }
    store["."]["icvp"] = {
        "viewOptionsVersion": 1, "backgroundType": 0, "backgroundColorRed": 1.0, "backgroundColorGreen": 1.0, "backgroundColorBlue": 1.0,
        "gridOffsetX": 0.0, "gridOffsetY": 0.0, "gridSpacing": 100.0, "arrangeBy": "none", "showIconPreview": True,
        "showItemInfo": False, "labelOnBottom": True, "textSize": 13.0, "iconSize": 128.0, "scrollPositionX": 0.0, "scrollPositionY": 0.0,
    }
    store["."]["vSrn"] = ("long", 1)
    store["Kubecord.app"]["Iloc"] = (150, 160)
    store["Applications"]["Iloc"] = (410, 160)
