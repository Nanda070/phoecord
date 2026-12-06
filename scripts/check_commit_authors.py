"""Fail when a commit in a range is authored by an AI assistant instead of the person.

    python scripts/check_commit_authors.py <base>..<head>

GitHub credits a commit to the account of its author's email, so a commit whose author is
`Claude <noreply@anthropic.com>` counts for nobody on the team: the contributor who made it does
not show in the contributors list or their own contribution graph. The author must be the person
(their own git user); an assistant is credited with a `Co-Authored-By:` trailer instead
(docs/AGENTS.md, "How to work"). CI runs this on every pull request's own commits.
"""
import subprocess
import sys

# Author emails that belong to an assistant, never to a contributor.
ASSISTANT_EMAILS = {"noreply@anthropic.com"}

FIX = """\
Set your own git identity, then rewrite the authors of this branch and push again:

    git config user.name  "<your GitHub login>"
    git config user.email "<id>+<login>@users.noreply.github.com"   # or a verified email
    git rebase --exec "git commit --amend --no-edit --reset-author" origin/main
    git push --force-with-lease

Credit the assistant with a trailer instead:  Co-Authored-By: Claude <noreply@anthropic.com>"""


def offenders(rev_range: str) -> list[str]:
    out = subprocess.run(
        ["git", "log", "--no-merges", "--format=%h%x00%an%x00%ae%x00%s", rev_range],
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
    ).stdout
    bad = []
    for line in out.splitlines():
        sha, name, email, subject = line.split("\0", 3)
        if email.strip().lower() in ASSISTANT_EMAILS:
            bad.append(f"  {sha}  {name} <{email}>  {subject}")
    return bad


def main() -> int:
    if len(sys.argv) != 2 or ".." not in sys.argv[1]:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    rev_range = sys.argv[1]
    bad = offenders(rev_range)
    if not bad:
        print(f"commit authors: ok ({rev_range})")
        return 0
    print("These commits are authored by an AI assistant, so GitHub credits nobody for them:")
    print("\n".join(bad))
    print()
    print(FIX)
    return 1


if __name__ == "__main__":
    sys.exit(main())
