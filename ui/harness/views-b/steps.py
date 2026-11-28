"""The panel steps ui/harness/views-b/run.sh replays, as JSON on stdout."""
import json

main = [
    {"do": "ready"}, {"do": "open", "payload": {"view": "settings"}, "wait": 900}, {"do": "log", "what": "settings"}, {"do": "shot", "name": "settings"},
    {"do": "type", "text": "battery", "wait": 300}, {"do": "shot", "name": "settings-toggle"},
    {"do": "type", "text": "remember", "wait": 300}, {"do": "shot", "name": "settings-choice"},
    {"do": "call", "target": "settings", "fn": "primary", "wait": 400}, {"do": "log", "what": "choice-edit"}, {"do": "shot", "name": "settings-choice-edit"},
    {"do": "call", "target": "detail", "fn": "choose", "args": [3], "wait": 400}, {"do": "log", "what": "choice-picked"},
    {"do": "call", "target": "detail", "fn": "done", "wait": 200},
    {"do": "type", "text": "search folders", "wait": 300}, {"do": "call", "target": "settings", "fn": "primary", "wait": 400},
    {"do": "log", "what": "folders"}, {"do": "shot", "name": "settings-folders"},
    {"do": "call", "target": "detail", "fn": "startAdd", "wait": 600}, {"do": "shot", "name": "settings-folders-add"},
    {"do": "call", "target": "detail", "fn": "done"},
    {"do": "type", "text": "shortcut", "wait": 300}, {"do": "call", "target": "settings", "fn": "primary", "wait": 300},
    {"do": "log", "what": "hotkey"}, {"do": "shot", "name": "settings-hotkey"},
    {"do": "call", "target": "detail", "fn": "done"},
    {"do": "type", "text": "clear clip", "wait": 300}, {"do": "shot", "name": "settings-action"},
    {"do": "call", "target": "settings", "fn": "primary", "wait": 500}, {"do": "logext", "what": "clear-sheet"}, {"do": "shot", "name": "settings-confirm"},
    {"do": "esc", "wait": 300}, {"do": "logext", "what": "clear-cancel"},
    {"do": "type", "text": "health", "wait": 600}, {"do": "shot", "name": "settings-info"},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "themes"}, "wait": 1200}, {"do": "logext", "what": "themes"}, {"do": "shot", "name": "themes"},
    {"do": "down", "wait": 200}, {"do": "log", "what": "themes-down"},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "menu"}, "wait": 900}, {"do": "logext", "what": "menu"}, {"do": "shot", "name": "menu"},
    {"do": "type", "text": "install", "wait": 500}, {"do": "shot", "name": "menu-search"}, {"do": "type", "text": "", "wait": 300},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "omarchy"}, "wait": 900}, {"do": "log", "what": "omarchy"}, {"do": "shot", "name": "omarchy"},
    {"do": "close", "wait": 200}, {"do": "open", "wait": 400}, {"do": "type", "text": "extens", "wait": 700}, {"do": "enter", "wait": 900},
    {"do": "log", "what": "extensions"}, {"do": "shot", "name": "extensions"},
]
print(json.dumps(main))
