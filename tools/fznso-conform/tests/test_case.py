"""What a case expects, checked without a solver."""

from __future__ import annotations

from fznso_conform.case import Case, Decision

#: An optional pair `x`, `x_occurs` beside a plain decision `y`, under a
#: constraint that reads `x` only where it occurs.
CASE = Case(
    ident="example_opt",
    why="a value whose flag is false is not read",
    decisions=(
        Decision("x", range(1, 4), occurs="x_occurs"),
        Decision("x_occurs", (False, True), kind="bool"),
        Decision("y", range(1, 3)),
    ),
    constraint="true",
    holds=lambda a: not a["x_occurs"] or a["x"] != a["y"],
)


def test_a_value_that_does_not_occur_is_projected_away() -> None:
    assert CASE.project({"x": 3, "x_occurs": False, "y": 1}) == (None, False, 1)
    assert CASE.project({"x": 3, "x_occurs": True, "y": 1}) == (3, True, 1)


def test_expected_solutions_are_counted_once() -> None:
    expected = CASE.expected()
    # Where `x` occurs it differs from `y`: four assignments. Where it does
    # not, every value of `x` is one solution for each value of `y`: two.
    assert len(expected) == 6
    assert (None, False, 1) in expected
    assert (None, False, 2) in expected
    assert not any(x is not None and not occurs for x, occurs, _ in expected)


def test_a_plain_decision_is_always_read() -> None:
    assignment = {"x": 1, "x_occurs": False, "y": 2}
    read = [d.name for d in CASE.decisions if CASE.reads(d, assignment)]
    assert read == ["x_occurs", "y"]
