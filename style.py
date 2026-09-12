from color import Color, ansi
from pipes_core import PieceRole

def get_style_by_role(role):
    if role == PieceRole.FIXED:
        return ansi(fg=Color.WHITE, bold=True)
    if role == PieceRole.CONSTRAINED:
        return ansi(fg=Color.BRIGHT_YELLOW, bold=True)
    if role == PieceRole.FREE:
        return ansi(fg=Color.WHITE, bold=False)
    return ansi(fg=Color.BRIGHT_BLACK, bold=False)
