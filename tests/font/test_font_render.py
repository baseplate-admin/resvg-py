import base64
import json
import os
import sys

from pathlib import Path

import pytest
import resvg_py

BASE_DIR = Path(__file__).resolve().parent

with open(BASE_DIR / "expected_outputs.json", encoding="utf-8") as f:
    _expected = json.load(f)


@pytest.mark.skipif(
    sys.platform != "win32",
    reason="Runs only on Windows due to system font availability",
)
def test_with_system_font():
    path = os.path.join(BASE_DIR, "ink.svg")
    base = base64.b64encode(
        bytes(resvg_py.svg_to_bytes(svg_path=path)),
    ).decode("utf-8")
    assert base == _expected["with_system_font"]


def test_without_system_font():
    path = os.path.join(BASE_DIR, "ink.svg")
    base = base64.b64encode(
        bytes(resvg_py.svg_to_bytes(svg_path=path, skip_system_fonts=True))
    ).decode("utf-8")
    assert base == _expected["without_system_font"]


def test_with_kokoro_font():
    path = os.path.join(BASE_DIR, "ink.svg")
    font = str(Path(BASE_DIR, "font_dir", "Kokoro-Regular.ttf"))
    base = base64.b64encode(
        bytes(
            resvg_py.svg_to_bytes(
                svg_path=path, skip_system_fonts=True, font_files=[font]
            )
        )
    ).decode("utf-8")
    assert base == _expected["with_kokoro_font"]


def test_font_directory():
    path = os.path.join(BASE_DIR, "ink.svg")
    font = str(Path(BASE_DIR, "font_dir"))
    base = base64.b64encode(
        bytes(
            resvg_py.svg_to_bytes(
                svg_path=path, skip_system_fonts=True, font_dirs=[font]
            )
        )
    ).decode("utf-8")

    assert base == _expected["with_kokoro_font"]


@pytest.mark.parametrize("container", [bytes, bytearray])
def test_font_data(container):
    path = os.path.join(BASE_DIR, "ink.svg")
    font = container(Path(BASE_DIR, "font_dir", "Kokoro-Regular.ttf").read_bytes())
    base = base64.b64encode(
        bytes(
            resvg_py.svg_to_bytes(
                svg_path=path, skip_system_fonts=True, font_data=[font]
            )
        )
    ).decode("utf-8")
    assert base == _expected["with_kokoro_font"]


def test_nested_svg_uses_font_data():
    font = (BASE_DIR / "font_dir" / "Kokoro-Regular.ttf").read_bytes()
    svg = '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24">{}</svg>'
    child = svg.format(
        '<text x="1" y="18" font-family="Kokoro" font-size="16">A</text>'
    )
    encoded = base64.b64encode(child.encode()).decode("ascii")
    parent = svg.format(
        f'<image width="32" height="24" href="data:image/svg+xml;base64,{encoded}"/>'
    )

    blank = resvg_py.svg_to_bytes(svg_string=svg.format(""), skip_system_fonts=True)
    with_font = {"skip_system_fonts": True, "font_data": [font]}
    direct = resvg_py.svg_to_bytes(svg_string=child, **with_font)
    assert direct != blank
    assert resvg_py.svg_to_bytes(svg_string=parent, **with_font) == direct
    assert resvg_py.svg_to_bytes(svg_string=parent, skip_system_fonts=True) == blank


def test_invalid_font_data_is_skipped():
    path = os.path.join(BASE_DIR, "ink.svg")
    base = base64.b64encode(
        bytes(
            resvg_py.svg_to_bytes(
                svg_path=path, skip_system_fonts=True, font_data=[b"not a font"]
            )
        )
    ).decode("utf-8")
    assert base == _expected["without_system_font"]


def test_font_cache_consistency():
    path = os.path.join(BASE_DIR, "ink.svg")
    font = str(Path(BASE_DIR, "font_dir"))
    first = resvg_py.svg_to_bytes(svg_path=path, skip_system_fonts=True, font_dirs=[font])
    second = resvg_py.svg_to_bytes(svg_path=path, skip_system_fonts=True, font_dirs=[font])
    assert first == second
