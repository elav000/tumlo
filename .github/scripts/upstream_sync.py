"""Trusted Tumlo sync controller. Invoke with python3 -I outside the candidate."""
import argparse
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import time

REPO = 'elav000/tumlo'
FORK = f'https://github.com/{REPO}.git'
UPSTREAM = 'https://github.com/crmne/spotifast.git'
TRIAL = 'probe/sync-protected-target'
# Emergency stop for production. Trial mode never targets main.
ENABLED = True
REQUIRED = {'scope', 'policy', 'quality', 'docs', 'Nix package', 'test (ubuntu-latest)',
            'test (macos-latest)', 'test (windows-latest)', 'test (windows-11-arm)'}
CONTROLS = ['.github', 'AGENTS.md', ':(glob)**/AGENTS.md', '.agents', '.codex',
            '.gitmodules', 'CONTRIBUTING.md', 'docs/superpowers']
BASELINE = 'docs/_reference/upstream-sync.md'


class Stop(Exception):
    pass


def require(ok, message):
    if not ok:
        raise Stop(message)


def git(work, *args):
    command = ['git', '--no-replace-objects', '-c', 'core.hooksPath=/dev/null',
               '-c', 'push.followTags=false', '-c', 'push.recurseSubmodules=no', *args]
    result = subprocess.run(command, cwd=work, text=True, stdout=subprocess.PIPE,
                            env={**os.environ, 'GIT_TERMINAL_PROMPT': '0'})
    require(not result.returncode, f'git {args[0]} failed; verify remote refs before retrying')
    return result.stdout.strip()


def api(path):
    response = subprocess.run(['gh', 'api', '--hostname', 'github.com', f'repos/{REPO}/{path}'],
                              check=True, text=True, capture_output=True, timeout=30)
    return json.loads(response.stdout)


def verify_ci(run, jobs, branch, sha):
    expected = dict(event='push', path='.github/workflows/ci.yml', head_branch=branch,
                    head_sha=sha, status='completed', conclusion='success')
    require(all(run.get(k) == v for k, v in expected.items()) and
            all((run.get(k) or {}).get('full_name') == REPO for k in ('repository', 'head_repository')),
            'CI did not succeed for this exact candidate')
    required = REQUIRED
    if branch.startswith('sync-candidate/trial-'):
        required = {'policy', 'scope', 'test (ubuntu-latest)'}
    for name in required:
        matches = [j for j in jobs if j['name'] == name]
        require(len(matches) == 1 and matches[0]['head_sha'] == sha and
                matches[0]['status'] == 'completed' and matches[0]['conclusion'] == 'success',
                f'Missing, ambiguous or unsuccessful CI job: {name}')


def wait_ci(branch, sha, deadline):
    path = f'actions/workflows/ci.yml/runs?event=push&branch={branch}&head_sha={sha}'
    while time.time() < deadline:
        runs = api(path)
        require(runs['total_count'] <= 1, 'Ambiguous CI runs')
        if runs['total_count'] == 1:
            run, = runs['workflow_runs']
            print(run['html_url'], run['status'], flush=True)
            if run['status'] == 'completed':
                jobs = api(f"actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100")
                require(jobs['total_count'] == len(jobs['jobs']), 'Incomplete CI job list')
                verify_ci(run, jobs['jobs'], branch, sha)
                require(time.time() < deadline, 'CI deadline exceeded')
                return run['html_url']
        time.sleep(min(60, max(0, deadline - time.time())))
    raise Stop('CI exceeded 90 minutes')


def recovery(old):
    return f'recovery/pre-upstream-{old}'


def tip(work, remote, branch):
    ref = f'refs/heads/{branch}'
    result = git(work, 'ls-remote', '--refs', remote, ref)
    if not result:
        return ''
    sha, name = result.split()
    require(name == ref and re.fullmatch('[0-9a-f]{40}', sha), 'Unexpected remote response')
    return sha


def push(work, *changes):
    # A blank expected SHA means create-only. No implicit tracking-branch leases.
    leases, refs = [], []
    for branch, expected, new in changes:
        ref = f'refs/heads/{branch}'
        leases.append(f'--force-with-lease={ref}:{expected}')
        refs.append(f'{new}:{ref}')
    git(work, 'push', '--atomic', *leases, FORK, *refs)


def save(root, state):
    temp = root / 'state.tmp'
    temp.write_text(json.dumps(state, indent=2))
    temp.replace(root / 'state.json')
    print(json.dumps(state), flush=True)


def target(trial):
    require(trial or ENABLED, 'Production publishing is disabled')
    return TRIAL if trial else 'main'


def check_trial_rule():
    owner = [{'actor_type': 'User', 'actor_id': 12959403, 'bypass_mode': 'always'}]
    for name in (TRIAL, 'main'):
        rules = api('rules/branches/' + name.replace('/', '%2F'))
        updates = [r for r in rules if r['type'] == 'update']
        require(len(updates) == 1, f'Unexpected update rules on {name}')
        rule = api(f"rulesets/{updates[0]['ruleset_id']}")
        require(rule['enforcement'] == 'active' and rule['target'] == 'branch' and
                rule['conditions'] == {'ref_name': {'include': ['refs/heads/' + name], 'exclude': []}} and
                rule.get('bypass_actors') == owner, f'Cannot verify owner-only protection on {name}')


def validate_replay(work, state, sha):
    # Rebase preserves author, original author time and subject in order. Extra
    # commits for the baseline and repairs cannot substitute for a missing row.
    def history(tip):
        return git(work, 'log', '--reverse', '--format=%at%x09%an%x09%ae%x09%s',
                   state['upstream'] + '..' + tip).splitlines()
    original = history(state['old'])
    require(history(sha)[:len(original)] == original, 'Fork history changed; inspect range-diff')
    expected = git(work, 'show', state['old'] + ':' + BASELINE)
    expected = expected.replace(f"`crmne/spotifast:main` at `{state['base']}`",
                                f"`crmne/spotifast:main` at `{state['upstream']}`", 1)
    marker = r'`(recovery/pre-upstream-[a-z0-9-]+)`\. Earlier recovery refs are'
    expected, count = re.subn(marker, f"`{recovery(state['old'])}`. Earlier recovery refs are" + r'\n`\1`,', expected)
    require(count == 1 and git(work, 'show', sha + ':' + BASELINE) == expected,
            'Only the exact sync baseline and recovery update are permitted')


def validate_report(work, state, sha):
    path = state['report']
    changes = git(work, 'diff', '--no-renames', '--name-status', state['old'], sha,
                  '--', 'docs/upstream-sync/')
    require(changes == f'A\t{path}' and
            git(work, 'ls-tree', sha, '--', path).startswith('100644 blob '),
            'Add exactly one new sync report without changing earlier reports')
    text = git(work, 'show', f'{sha}:{path}')
    compare = f"https://github.com/crmne/spotifast/compare/{state['base']}...{state['upstream']}"
    require(f'({compare})' in text, 'Sync report must link the exact upstream comparison')
    for title in ('Upstream changes', 'Tumlo integration'):
        section = re.search(rf'^## {title}\n(.*?)(?=^## |\Z)', text, re.M | re.S)
        require(section and section[1].strip(), f'Missing sync report section: {title}')


def prepare(root, trial):
    name = target(trial)
    root.mkdir(mode=0o700)
    work = root / 'work'
    git(root, 'init', '-q', 'work')
    for remote, label in [(FORK, 'fork'), (UPSTREAM, 'upstream')]:
        git(work, 'fetch', '--no-tags', remote, f'refs/heads/main:refs/sync/{label}')
    main = git(work, 'rev-parse', 'refs/sync/fork')
    upstream = git(work, 'rev-parse', 'refs/sync/upstream')
    require(not tip(work, FORK, 'sync-active/' + name), 'A previous run still owns the sync lock')
    base = git(work, 'merge-base', '--all', main, upstream)
    require(len(base.splitlines()) == 1, 'Ambiguous merge base')
    old = main
    report = None
    if trial:
        check_trial_rule()
        require(base == upstream, 'Trial requires a current fork')
        require(not tip(work, FORK, TRIAL), 'Trial target already exists')
        # Two sibling commits exercise a real non-fast-forward without changing source.
        tree = git(work, 'rev-parse', main + '^{tree}')
        old = git(work, 'commit-tree', tree, '-p', main, '-m', 'Disposable pre-sync target')
        candidate = git(work, 'commit-tree', tree, '-p', main, '-m', 'Disposable replacement')
        push(work, (TRIAL, '', old))
    else:
        if base == upstream:
            print('Already current:', main, upstream)
            return
        doc = git(work, 'show', main + ':' + BASELINE)
        require(f'`crmne/spotifast:main` at `{base}`' in doc, 'Unexpected upstream divergence')
        candidate = old
        # Pin the filename across repairs, including runs crossing midnight UTC.
        day = time.strftime('%Y-%m-%d', time.gmtime())
        report = f'docs/upstream-sync/{day}.md'
        if git(work, 'ls-tree', main, '--', report):
            report = f'docs/upstream-sync/{day}-{upstream[:12]}.md'
    git(work, 'checkout', '-q', '--detach', candidate)
    save(root, dict(target=name, old=old, main=main, upstream=upstream, base=base,
                    recovery=recovery(old), report=report, nonce=secrets.token_hex(8), attempts=[]))


def branch(state, index):
    prefix = 'trial-' if state['target'] == TRIAL else ''
    return f"sync-candidate/{prefix}{state['old']}-{state['upstream']}-{index}-{state['nonce']}"


def load(root, trial):
    name = target(trial)
    state = json.loads((root / 'state.json').read_text())
    require(state['target'] == name and re.fullmatch('[0-9a-f]{16}', state['nonce']), 'Wrong target or run')
    work = root / 'work'
    require(len(state['attempts']) <= 3 and all(re.fullmatch('[0-9a-f]{40}', sha) for sha in
            [state['old'], state['main'], state['upstream'], *state['attempts']]), 'Invalid state')
    require(tip(work, FORK, name) == state['old'] and tip(work, FORK, 'main') == state['main'] and
            tip(work, UPSTREAM, 'main') == state['upstream'], 'Remote tips changed')
    if trial:
        check_trial_rule()
    sha = git(work, 'rev-parse', 'HEAD')
    require(not git(work, 'status', '--porcelain') and
            not Path(work, '.git/rebase-merge').exists(), 'Unfinished or dirty candidate')
    git(work, 'merge-base', '--is-ancestor', state['upstream'], sha)
    require(not git(work, 'rev-list', '--merges', state['old'] + '..' + sha), 'Merge commits forbidden')
    require(not git(work, 'diff', '--name-only', state['old'], sha, '--', *CONTROLS),
            'Automation or policy changed; manual integration required')
    if trial:
        require(git(work, 'rev-list', '--parents', '-1', sha) == sha + ' ' + state['main'] and
                sha != state['old'] and not git(work, 'diff', '--name-only', state['main'], sha),
                'Trial must be a sibling with the same tree')
    else:
        validate_replay(work, state, sha)
        validate_report(work, state, sha)
    return work, state, sha


def submit(root, trial):
    work, state, sha = load(root, trial)
    attempts = state['attempts']
    require(len(attempts) < 3 and sha not in attempts, 'Repeated candidate or repair limit reached')
    ref = branch(state, len(attempts))
    require(not tip(work, FORK, ref), 'Candidate exists')
    lock = 'sync-active/' + state['target']
    previous = attempts[-1] if attempts else ''
    require(tip(work, FORK, lock) == previous, 'Unexpected active run')
    state['deadline'] = time.time() + 5400
    push(work, (lock, previous, sha), (ref, '', sha))
    attempts.append(sha)
    save(root, state)
    print('Submitted', ref)


def cleanup(work, state):
    changes = [(branch(state, i), sha, '') for i, sha in enumerate(state['attempts'])]
    push(work, *changes, ('sync-active/' + state['target'], state['attempts'][-1], ''))


def publish(root, trial):
    work, state, sha = load(root, trial)
    require(state['attempts'] and state['attempts'][-1] == sha, 'Not the submitted commit')
    ref = branch(state, len(state['attempts']) - 1)
    url = wait_ci(ref, sha, state['deadline'])
    require(load(root, trial) == (work, state, sha), 'Candidate changed during CI')
    name, old = state['target'], state['old']
    require(tip(work, FORK, ref) == sha and tip(work, FORK, 'sync-active/' + name) == sha,
            'Remote candidate changed')
    backup = recovery(old)
    require(not tip(work, FORK, backup), 'Recovery ref already exists')
    push(work, (backup, '', old))
    require(tip(work, FORK, backup) == old, 'Could not verify recovery ref')
    push(work, (name, old, sha))
    try:
        require(tip(work, FORK, name) == sha, 'Target moved')
        require(tip(work, UPSTREAM, 'main') == state['upstream'], 'Upstream advanced')
        cleanup(work, state)
    except Exception as error:
        raise Stop(f'{sha} published; verification or cleanup failed: {error}') from error
    print('Verified', name, sha, '0 behind', state['upstream'], 'recovery', backup, url)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('operation', choices=['prepare', 'submit', 'publish'])
    parser.add_argument('directory', type=Path)
    parser.add_argument('--trial', action='store_true')
    args = parser.parse_args()
    try:
        globals()[args.operation](args.directory.resolve(), args.trial)
    except (Stop, OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
        sys.exit(f'Sync stopped: {error}')
