"""Tests for the pure decisions of the auto rally."""

from adb_auto_player.games.clash_of_critters.rally import (
    CardStatus,
    RallyCard,
    RejoinGate,
    pick_candidate,
    spiral_moves,
)

COOLDOWN = 60


def _card(y: int, status: CardStatus, x: int = 500) -> RallyCard:
    return RallyCard(x=x, y=y, status=status)


def test_pick_candidate_skips_full_and_joined() -> None:
    cards = [_card(100, CardStatus.FULL), _card(200, CardStatus.JOINED)]
    assert pick_candidate(cards) is None


def test_pick_candidate_takes_topmost_open_or_waiting() -> None:
    low = _card(900, CardStatus.OPEN)
    high = _card(300, CardStatus.WAITING)
    assert pick_candidate([low, high]) is high


def test_pick_candidate_ignores_taken_cards_above() -> None:
    taken = _card(100, CardStatus.FULL)
    open_card = _card(800, CardStatus.OPEN)
    assert pick_candidate([taken, open_card]) is open_card


def test_pick_candidate_ties_go_to_the_left_card() -> None:
    right = _card(400, CardStatus.OPEN, x=800)
    left = _card(400, CardStatus.OPEN, x=200)
    assert pick_candidate([right, left]) is left


def test_pick_candidate_none_when_empty() -> None:
    assert pick_candidate([]) is None


def test_gate_first_entry_needs_the_megaphone() -> None:
    gate = RejoinGate(COOLDOWN)
    assert gate.may_enter(megaphone_visible=False, now=0) is False
    assert gate.may_enter(megaphone_visible=True, now=0) is True


def test_gate_blocks_until_the_cooldown_is_over() -> None:
    gate = RejoinGate(COOLDOWN)
    gate.entered(100)
    assert gate.may_enter(megaphone_visible=True, now=159) is False
    assert gate.may_enter(megaphone_visible=True, now=160) is True


def test_gate_still_needs_the_megaphone_after_the_cooldown() -> None:
    gate = RejoinGate(COOLDOWN)
    gate.entered(100)
    assert gate.may_enter(megaphone_visible=False, now=500) is False


def test_gate_zero_cooldown() -> None:
    gate = RejoinGate(0)
    gate.entered(100)
    assert gate.may_enter(megaphone_visible=True, now=100) is True


def test_spiral_first_moves() -> None:
    assert spiral_moves(6) == [(1, 0), (0, 1), (-1, 0), (-1, 0), (0, -1), (0, -1)]


def test_spiral_length_and_empty() -> None:
    assert len(spiral_moves(24)) == 24
    assert spiral_moves(0) == []
    assert spiral_moves(-3) == []


def test_spiral_never_revisits() -> None:
    x = y = 0
    seen = {(0, 0)}
    for dx, dy in spiral_moves(24):
        x, y = x + dx, y + dy
        assert (x, y) not in seen
        seen.add((x, y))
