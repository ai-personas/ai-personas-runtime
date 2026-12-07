"""Read TAR metadata or one regular member, without filesystem extraction."""
import json
import sys
import tarfile

MAX_MEMBER_BYTES = 64 * 1024 * 1024
MAX_ARCHIVE_ENTRIES = 100_000
CHUNK_SIZE = 65536


def main():
    source, destination = sys.argv[1:3]
    wanted = int(sys.argv[3]) if len(sys.argv) == 5 else None
    entries = []
    with tarfile.open(source, mode="r:*") as archive:
        for index, entry in enumerate(archive):
            if wanted is not None:
                if index != wanted:
                    continue
                if entry.name != sys.argv[4]:
                    raise ValueError("The package changed since it was opened. Return to the file list and select it again.")
                if not entry.isfile():
                    raise ValueError("Only regular archive members have a file preview; links are not followed.")
                if entry.size > MAX_MEMBER_BYTES:
                    raise ValueError(
                        f"Archive member exceeds the {MAX_MEMBER_BYTES // (1024 * 1024)} MiB preview extraction limit."
                    )
                extracted = 0
                with archive.extractfile(entry) as member, open(destination, "wb") as output:
                    while True:
                        chunk = member.read(CHUNK_SIZE)
                        if not chunk:
                            break
                        extracted += len(chunk)
                        if extracted > MAX_MEMBER_BYTES:
                            raise ValueError(
                                f"Archive member exceeds the {MAX_MEMBER_BYTES // (1024 * 1024)} MiB preview extraction limit."
                            )
                        output.write(chunk)
                return
            if entry.isdir():
                continue
            if len(entries) >= MAX_ARCHIVE_ENTRIES:
                raise ValueError("Archive exceeds the maximum preview entry limit.")
            note = None
            if entry.issym():
                note = f"Symbolic link to {entry.linkname} (not followed)"
            elif entry.islnk():
                note = f"Hard link to {entry.linkname} (not followed)"
            elif not entry.isfile():
                note = "Special archive entry; no file preview"
            entries.append(dict(index=index, name=entry.name, size=entry.size, note=note))
    if wanted is not None:
        raise ValueError("The selected member is no longer present in this package.")
    with open(destination, "w", encoding="utf-8") as output:
        json.dump(entries, output, ensure_ascii=True)


if __name__ == "__main__":
    main()
