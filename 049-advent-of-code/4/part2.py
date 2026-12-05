#!/usr/bin/env python3

import sys


def okatpos(c: str, pos: int, seqlen: int, code: list[str]) -> bool:
    for i in range(pos, len(code), seqlen):
        if code[i] != "?" and code[i] != c:
            return False
    return True


def solve(code: list[str]) -> int:
    chars = {c for c in code if c != "?"}
    if len(chars) == 0:
        chars.add("x")

    print(f"code: {code}, chars: {chars}")
    for seqlen in range(1, len(code) + 1):
        print(f"seqlen: {seqlen}")
        pattern = []
        for i in range(seqlen):
            pattern.append(set())
            for c in chars:
                if okatpos(c, i, seqlen, code):
                    print(f"i: {i}, c: {c}")
                    pattern[i].add(c)
            if len(pattern[i]) == 0:
                break
        else:
            print(f"pattern: {pattern}")
            return seqlen

    # for seqlen in range(1, len(code)):
    #   pattern = []
    #   for i in range(seqlen):
    #       for c in chars:
    #           if okatpos(c, i, seqlen, code):
    #               pattern.append(c)
    #               break
    #       if len(pattern) != i + 1:
    #           break
    #   print(f"seqlen: {seqlen}, pattern: {pattern}")
    #   if len(pattern) == seqlen:
    #       return seqlen

    print(f"no pattern found!?")
    sys.exit(42)


total = 0
with open("/dev/stdin", "r") as f:
    code = []
    for line in f:
        code.extend(list(line.strip()))

    total = solve(code)

    # for line in f:
    #   total += solve(list(line.strip()))

print(total)
