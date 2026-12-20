"""Small, GUI-independent helpers for local media."""
from pathlib import Path

MEDIA_EXTENSIONS = frozenset({'.mp4', '.m4v', '.mkv', '.mov', '.webm', '.avi', '.mpeg', '.mpg', '.m2ts', '.ogv', '.mp3', '.flac', '.ogg', '.opus', '.wav', '.m4a', '.aac'})


def folder_media(path):
    """List files in one directory, without walking into subdirectories."""
    return sorted((p for p in Path(path).iterdir() if p.is_file() and p.suffix.lower() in MEDIA_EXTENSIONS), key=lambda p: p.name.casefold())


def format_time(value):
    try:
        seconds = max(0, int(float(value)))
    except (ValueError, TypeError, OverflowError):
        seconds = 0
    hours, remainder = divmod(seconds, 3600)
    minutes, seconds = divmod(remainder, 60)
    return f'{hours}:{minutes:02}:{seconds:02}' if hours else f'{minutes}:{seconds:02}'
