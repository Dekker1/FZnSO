"""The optional forms: every `_opt` constraint of the registry.

No type at the interface admits a missing value, so a variable that may not
occur is two decisions here as well: its value, and a `bool` that says whether
it occurs. The value half names its flag through `Decision.occurs`, and the
harness then leaves a value whose flag is false out of the comparison. A solver
may report any value there, and the meaning below never reads it.

Each predicate takes the elements as a list in which `None` stands for one that
does not occur, so a predicate cannot read a value it must not: `None` compares
with nothing.

A constraint that is not functional is driven in three forms: itself, its
reified form, and implied by a decision `r`, the way MiniZinc builds an implied
form where the registry gives no `_imp` file.

There are no float cases, as elsewhere in this suite: the float forms repeat
the integer ones over another type.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator, Sequence
from itertools import combinations
from typing import Any

from fznso_conform.case import Case, Decision

BOOLS = (True, False)

Assignment = dict[str, Any]


def _subsets(universe: Sequence[int]) -> tuple[frozenset[int], ...]:
    return tuple(
        frozenset(c) for n in range(len(universe) + 1) for c in combinations(universe, n)
    )


def _opt(name: str, values: Sequence[Any], kind: str = "int") -> tuple[Decision, Decision]:
    """An optional variable: its value, and the flag `<name>_o`."""
    return (
        Decision(name, values, kind, occurs=f"{name}_o"),
        Decision(f"{name}_o", BOOLS, kind="bool"),
    )


def _opts(names: Sequence[str], values: Sequence[Any], kind: str = "int") -> tuple[Decision, ...]:
    return tuple(d for name in names for d in _opt(name, values, kind))


def _read(a: Assignment, names: Sequence[str]) -> list[Any]:
    """The elements `names`, with `None` for one that does not occur."""
    return [a[n] if a[f"{n}_o"] else None for n in names]


def _pair(names: Sequence[str]) -> str:
    """The two arguments an optional list is passed as."""
    return f"[{', '.join(names)}], [{', '.join(f'{n}_o' for n in names)}]"


def _forms(
    ident: str,
    why: str,
    decisions: Sequence[Decision],
    arguments: str,
    holds: Callable[[Assignment], bool],
    params: str = "",
) -> Iterator[Case]:
    """A constraint, its reified form, and its implied form."""
    r = Decision("r", BOOLS, kind="bool")
    yield Case(ident, why, decisions, f"fzn_{ident}({arguments})", holds, params)
    yield Case(
        f"{ident}_reif",
        f"reified: {why}",
        (*decisions, r),
        f"fzn_{ident}_reif({arguments}, r)",
        lambda a: a["r"] == holds(a),
        params,
    )
    yield Case(
        ident,
        f"implied: {why}",
        (*decisions, r),
        f"r -> fzn_{ident}({arguments})",
        lambda a: not a["r"] or holds(a),
        params,
    )


def _functional(
    ident: str,
    why: str,
    decisions: Sequence[Decision],
    arguments: str,
    holds: Callable[[Assignment], bool],
) -> Iterator[Case]:
    """A functional constraint, which names no reified or implied form."""
    yield Case(ident, why, decisions, f"fzn_{ident}({arguments})", holds)


# ---------------------------------------------------------------------------
# What each constraint means, over elements that may be `None`
# ---------------------------------------------------------------------------


def _pairs(n: int) -> Iterator[tuple[int, int]]:
    return combinations(range(n), 2)


def _all_different(xs: Sequence[Any]) -> bool:
    present = [x for x in xs if x is not None]
    return len(present) == len(set(present))


def _peak(start: Sequence[Any], duration: Sequence[int], resource: Sequence[int]) -> int:
    """The largest total resource use at any one time, over the tasks that occur."""
    tasks = [(s, d, r) for s, d, r in zip(start, duration, resource) if s is not None]
    times = {t for s, d, _ in tasks for t in (s, s + d)}
    return max((sum(r for s, d, r in tasks if s <= t < s + d) for t in times), default=0)


def _machine_ok(
    start: Sequence[Any],
    duration: Sequence[int],
    resource: Sequence[int],
    machine: Sequence[int],
    capacity: dict[int, int],
    upper: bool,
) -> bool:
    """The bound of each machine holds at every time some task occupies it."""
    tasks = [
        (s, d, r, m) for s, d, r, m in zip(start, duration, resource, machine) if s is not None
    ]
    for m, bound in capacity.items():
        for t in {t for s, d, _, _ in tasks for t in (s, s + d)}:
            running = [r for s, d, r, mm in tasks if mm == m and s <= t < s + d]
            if running and not (sum(running) <= bound if upper else sum(running) >= bound):
                return False
    return True


def _disjunctive(start: Sequence[Any], duration: Sequence[int], strict: bool) -> bool:
    return all(
        start[i] is None
        or start[j] is None
        or (not strict and (duration[i] == 0 or duration[j] == 0))
        or start[i] + duration[i] <= start[j]
        or start[j] + duration[j] <= start[i]
        for i, j in _pairs(len(start))
    )


def _loads(bin: Sequence[Any], weight: Sequence[int], bins: Sequence[int]) -> list[int] | None:
    """The load of each bin, or `None` if an item that occurs is in no bin."""
    if any(b is not None and b not in bins for b in bin):
        return None
    return [sum(w for b, w in zip(bin, weight) if b == target) for target in bins]


def _counts(xs: Sequence[Any], cover: Sequence[int]) -> list[int]:
    return [sum(1 for x in xs if x == c) for c in cover]


def _closed(xs: Sequence[Any], cover: Sequence[int]) -> bool:
    return all(x is None or x in cover for x in xs)


def _increasing(xs: Sequence[Any], strict: bool) -> bool:
    present = [x for x in xs if x is not None]
    return all(a < b if strict else a <= b for a, b in zip(present, present[1:]))


def _precede(s: int, t: int, xs: Sequence[Any]) -> bool:
    """Every `t` has an `s` before it. `None` is neither."""
    return all(x != t or s in xs[:j] for j, x in enumerate(xs))


def _inverse(f: Sequence[Any], f_offset: int, invf: Sequence[Any], invf_offset: int) -> bool:
    forward = {(i + f_offset, v) for i, v in enumerate(f) if v is not None}
    backward = {(v, j + invf_offset) for j, v in enumerate(invf) if v is not None}
    return forward == backward


def _arg_extreme(xs: Sequence[Any], offset: int, index: int, largest: bool) -> bool:
    """`index` is the first position of an extreme element that occurs."""
    present = [x for x in xs if x is not None]
    if not present:
        return index == offset
    extreme = max(present) if largest else min(present)
    return index == offset + xs.index(extreme)


def _arg_val(xs: Sequence[Any], offset: int, value: Any, index: int) -> bool:
    """`index` is the first position that agrees with `value`, `None` included."""
    return value in xs and index == offset + xs.index(value)


def _if_then_else(conditions: Sequence[bool], values: Sequence[Any], result: Any) -> bool:
    for condition, value in zip(conditions, values):
        if condition:
            return result == value
    return True


def _circuit(xs: Sequence[Any], offset: int) -> bool:
    """The nodes that occur form one circuit among themselves."""
    succ = {offset + i: x for i, x in enumerate(xs) if x is not None}
    if not succ:
        return True
    if any(x == v or x not in succ for v, x in succ.items()):
        return False
    start = next(iter(succ))
    seen, node = {start}, succ[start]
    while node not in seen:
        seen.add(node)
        node = succ[node]
    return node == start and len(seen) == len(succ)


def _table(xs: Sequence[Any], rows: Sequence[Sequence[Any]]) -> bool:
    """Some row agrees wherever both the element and the entry occur."""
    return any(all(x is None or e is None or x == e for x, e in zip(xs, row)) for row in rows)


# ---------------------------------------------------------------------------
# The cases
# ---------------------------------------------------------------------------

X3 = ("x1", "x2", "x3")
S3 = ("s1", "s2", "s3")
B3 = ("b1", "b2", "b3")


def _cases() -> Iterator[Case]:
    # --- Ordering -----------------------------------------------------------
    yield from _forms(
        "int_all_different_opt",
        "two values for three elements, so one has to be left out",
        _opts(X3, range(1, 3)),
        _pair(X3),
        lambda a: _all_different(_read(a, X3)),
    )

    counts = (Decision("c1", range(0, 3)), Decision("c2", range(0, 3)))
    x2 = ("x1", "x2")
    yield from _functional(
        "int_global_cardinality_opt",
        "an element that does not occur counts for no value",
        (*_opts(x2, range(1, 4)), *counts),
        f"{_pair(x2)}, [1, 2], [c1, c2]",
        lambda a: _counts(_read(a, x2), [1, 2]) == [a["c1"], a["c2"]],
    )
    yield from _functional(
        "int_global_cardinality_opt",
        "zero is covered, so the value given to a missing element must avoid it",
        (*_opts(x2, range(0, 2)), *counts),
        f"{_pair(x2)}, [0, 1], [c1, c2]",
        lambda a: _counts(_read(a, x2), [0, 1]) == [a["c1"], a["c2"]],
    )
    yield from _forms(
        "int_global_cardinality_closed_opt",
        "only an element that occurs has to take a covered value",
        (*_opts(x2, range(1, 4)), *counts),
        f"{_pair(x2)}, [1, 2], [c1, c2]",
        lambda a: _closed(_read(a, x2), [1, 2])
        and _counts(_read(a, x2), [1, 2]) == [a["c1"], a["c2"]],
    )
    yield from _forms(
        "int_global_cardinality_low_up_opt",
        "a lower bound of one, which a missing element cannot meet",
        _opts(X3, range(1, 4)),
        f"{_pair(X3)}, [1, 2], [0, 1], [1, 2]",
        lambda a: all(
            lo <= n <= hi for lo, n, hi in zip([0, 1], _counts(_read(a, X3), [1, 2]), [1, 2])
        ),
    )
    yield from _forms(
        "int_global_cardinality_low_up_closed_opt",
        "bounds and closure together, over the elements that occur",
        _opts(X3, range(1, 4)),
        f"{_pair(X3)}, [1, 2], [0, 1], [1, 2]",
        lambda a: _closed(_read(a, X3), [1, 2])
        and all(
            lo <= n <= hi for lo, n, hi in zip([0, 1], _counts(_read(a, X3), [1, 2]), [1, 2])
        ),
    )

    yield from _forms(
        "int_increasing_opt",
        "a missing middle element, whose neighbours are still compared",
        _opts(X3, range(1, 3)),
        _pair(X3),
        lambda a: _increasing(_read(a, X3), strict=False),
    )
    yield from _forms(
        "int_strictly_increasing_opt",
        "equal neighbours across a missing element are still rejected",
        _opts(X3, range(1, 4)),
        _pair(X3),
        lambda a: _increasing(_read(a, X3), strict=True),
    )

    yield from _forms(
        "int_value_precede_opt",
        "an earlier value that does not occur precedes nothing",
        _opts(X3, range(0, 3)),
        f"1, 2, {_pair(X3)}",
        lambda a: _precede(1, 2, _read(a, X3)),
    )
    yield from _forms(
        "int_value_precede_chain_opt",
        "a chain of three, broken where a link does not occur",
        _opts(X3, range(1, 4)),
        f"[1, 2, 3], {_pair(X3)}",
        lambda a: _precede(1, 2, _read(a, X3)) and _precede(2, 3, _read(a, X3)),
    )

    f, g = ("f1", "f2"), ("g1", "g2")
    yield from _forms(
        "int_inverse_opt",
        "an element occurs exactly when its image points back at it",
        (*_opts(f, range(1, 3)), *_opts(g, range(1, 3))),
        f"[f1, f2], [f1_o, f2_o], 1, [g1, g2], [g1_o, g2_o], 1",
        lambda a: _inverse(_read(a, f), 1, _read(a, g), 1),
    )
    yield Case(
        "int_inverse_opt",
        "the two arrays numbered from different offsets",
        (*_opts(f, range(5, 7)), *_opts(g, range(0, 2))),
        "fzn_int_inverse_opt([f1, f2], [f1_o, f2_o], 0, [g1, g2], [g1_o, g2_o], 5)",
        lambda a: _inverse(_read(a, f), 0, _read(a, g), 5),
    )

    # --- Scheduling and packing ---------------------------------------------
    yield from _forms(
        "int_cumulative_opt",
        "a capacity of one, met only by leaving tasks out or apart",
        _opts(S3, range(0, 3)),
        f"{_pair(S3)}, [2, 1, 1], [1, 1, 1], 1",
        lambda a: _peak(_read(a, S3), [2, 1, 1], [1, 1, 1]) <= 1,
    )
    s2 = ("s1", "s2")
    machines = (Decision("m1", range(1, 3)), Decision("m2", range(1, 3)))
    yield from _forms(
        "int_cumulatives_opt",
        "an upper bound, which a task that does not occur cannot break",
        (*_opts(s2, range(0, 2)), *machines),
        f"{_pair(s2)}, [1, 1], [1, 1], [m1, m2], [1, 1], 1, true",
        lambda a: _machine_ok(
            _read(a, s2), [1, 1], [1, 1], [a["m1"], a["m2"]], {1: 1, 2: 1}, upper=True
        ),
    )
    yield Case(
        "int_cumulatives_opt",
        "a lower bound, which binds only where a task that occurs is running",
        (*_opts(s2, range(0, 2)), *machines),
        f"fzn_int_cumulatives_opt({_pair(s2)}, [1, 1], [1, 1], [m1, m2], [2, 2], 1, false)",
        lambda a: _machine_ok(
            _read(a, s2), [1, 1], [1, 1], [a["m1"], a["m2"]], {1: 2, 2: 2}, upper=False
        ),
    )
    yield from _forms(
        "int_disjunctive_opt",
        "a zero-duration task that occurs may coincide with anything",
        _opts(S3, range(0, 3)),
        f"{_pair(S3)}, [1, 0, 1]",
        lambda a: _disjunctive(_read(a, S3), [1, 0, 1], strict=False),
    )
    yield from _forms(
        "int_disjunctive_strict_opt",
        "a zero-duration task that occurs must still be separated",
        _opts(S3, range(0, 3)),
        f"{_pair(S3)}, [1, 0, 1]",
        lambda a: _disjunctive(_read(a, S3), [1, 0, 1], strict=True),
    )

    yield from _forms(
        "int_bin_packing_opt",
        "an item too heavy for either bin, which can only be left out",
        _opts(B3, range(1, 3)),
        f"{_pair(B3)}, [1, 1, 3], [2, 1], 1",
        lambda a: all(
            load <= cap for load, cap in zip(_loads(_read(a, B3), [1, 1, 3], [1, 2]) or [9], [2, 1])
        ),
    )
    yield Case(
        "int_bin_packing_opt",
        "bins numbered from five",
        _opts(B3, range(5, 7)),
        f"fzn_int_bin_packing_opt({_pair(B3)}, [1, 1, 2], [2, 1], 5)",
        lambda a: all(
            load <= cap for load, cap in zip(_loads(_read(a, B3), [1, 1, 2], [5, 6]) or [9], [2, 1])
        ),
    )
    loads = (Decision("l1", range(0, 5)), Decision("l2", range(0, 5)))
    yield from _functional(
        "int_bin_packing_load_opt",
        "an item that does not occur adds to no load",
        (*_opts(B3, range(1, 3)), *loads),
        f"{_pair(B3)}, [1, 1, 2], [l1, l2], 1",
        lambda a: _loads(_read(a, B3), [1, 1, 2], [1, 2]) == [a["l1"], a["l2"]],
    )

    # --- Array --------------------------------------------------------------
    index = Decision("i", range(1, 4))
    for name, largest in (("max", True), ("min", False)):
        yield from _functional(
            f"int_array_arg_{name}_opt",
            "ties, missing elements, and no element at all",
            (*_opts(X3, range(1, 3)), index),
            f"{_pair(X3)}, 1, i",
            lambda a, largest=largest: _arg_extreme(_read(a, X3), 1, a["i"], largest),
        )
        yield from _functional(
            f"bool_array_arg_{name}_opt",
            "a missing element is neither false nor true",
            (*_opts(X3, BOOLS, "bool"), index),
            f"{_pair(X3)}, 1, i",
            lambda a, largest=largest: _arg_extreme(_read(a, X3), 1, a["i"], largest),
        )
    yield from _functional(
        "int_array_arg_max_opt",
        "positions numbered from zero",
        (*_opts(X3, range(1, 3)), Decision("i", range(0, 3))),
        f"{_pair(X3)}, 0, i",
        lambda a: _arg_extreme(_read(a, X3), 0, a["i"], largest=True),
    )
    for kind, values in (("int", range(1, 3)), ("bool", BOOLS)):
        yield from _functional(
            f"{kind}_array_arg_val_opt",
            "a value that does not occur is found at the first missing element",
            (*_opts(X3, values, kind), *_opt("v", values, kind), index),
            f"{_pair(X3)}, 1, v, v_o, i",
            lambda a: _arg_val(_read(a, X3), 1, _read(a, ["v"])[0], a["i"]),
        )

    conditions = (Decision("c1", BOOLS, kind="bool"), Decision("c2", BOOLS, kind="bool"))
    for kind, mzn, values in (
        ("int", "int", range(1, 3)),
        ("bool", "bool", BOOLS),
        ("set_of_int", "set of int", _subsets((1,))),
    ):
        yield from _functional(
            f"{kind}_if_then_else_opt",
            "the branch taken may not occur, and no branch may be taken",
            (*conditions, *_opts(x2, values, mzn), *_opt("y", values, mzn)),
            f"[c1, c2], {_pair(x2)}, y, y_o",
            lambda a: _if_then_else(
                [a["c1"], a["c2"]], _read(a, x2), _read(a, ["y"])[0]
            ),
        )

    # --- Set ----------------------------------------------------------------
    yield from _functional(
        "int_array_union_opt",
        "only the elements that occur are in the result",
        (*_opts(X3, range(1, 3)), Decision("s", _subsets((1, 2)), "set of int")),
        f"{_pair(X3)}, s",
        lambda a: a["s"] == frozenset(x for x in _read(a, X3) if x is not None),
    )

    # --- Graph --------------------------------------------------------------
    yield from _forms(
        "int_circuit_opt",
        "a circuit over two of three nodes, over all three, or over none",
        _opts(X3, range(1, 4)),
        f"{_pair(X3)}, 1",
        lambda a: _circuit(_read(a, X3), 1),
    )
    yield Case(
        "int_circuit_opt",
        "nodes numbered from zero",
        _opts(X3, range(0, 3)),
        f"fzn_int_circuit_opt({_pair(X3)}, 0)",
        lambda a: _circuit(_read(a, X3), 0),
    )
    yield from _forms(
        "int_table_opt",
        "a wildcard entry, and an element that matches every entry",
        _opts(x2, range(1, 3)),
        f"{_pair(x2)}, [1, 0, 2, 2], [true, false, true, true]",
        lambda a: _table(_read(a, x2), [[1, None], [2, 2]]),
    )


CASES = tuple(_cases())
