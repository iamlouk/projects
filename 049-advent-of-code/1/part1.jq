. | group_by(.) | map({ val: .[0], count: length }) | sort_by(-.count) | (.[0].val * .[1].val * .[2].val)
