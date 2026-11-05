"""Intensity saved on a CAM operation as a Chipwise attribute.

The value travels with the Fusion document. An operation without one is at
the palette's default, the middle of the slider.
"""
import math

GROUP = "MymillCuttingData"
KEY = "intensity-v1"


def clean(value):
    """A whole number from 0 to 100, or None for the default."""
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or not 0 <= value <= 100:
        raise ValueError("Intensity must be between 0 and 100")
    return int(round(value))


def read(entity):
    """The saved intensity, or None when there is none or it cannot be read."""
    try:
        attribute = entity.attributes.itemByName(GROUP, KEY)
        return clean(float(attribute.value)) if attribute else None
    except (AttributeError, RuntimeError, TypeError, ValueError):
        return None


def write(entity, value):
    """Save the intensity, or remove it when value is None. Returns what reads back."""
    level = clean(value)
    attribute = entity.attributes.itemByName(GROUP, KEY)
    if level is None:
        if attribute:
            attribute.deleteMe()
    else:
        entity.attributes.add(GROUP, KEY, str(level))
    saved = read(entity)
    if saved != level:
        raise ValueError("Saved intensity could not be read back")
    return saved
