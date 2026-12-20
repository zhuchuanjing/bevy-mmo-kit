"""读取按字段名和值交替排列的原始 TSV 表。"""
def table(path):
    with path.open(encoding="utf-8-sig") as source:
        for line in source:
            fields = line.rstrip("\r\n").split("\t")
            if fields[0] == "ID":
                yield int(fields[1]), dict(zip(fields[::2], fields[1::2]))


def rows(path):
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        fields = line.split("\t")
        if fields[0] == "ID":
            yield dict(zip(fields[::2], fields[1::2]))
