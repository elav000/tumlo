"""No network, credentials or writes to the developer checkout."""
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import sys

sys.dont_write_bytecode = True
import upstream_sync as sync


def git(directory, *args):
    return subprocess.check_output(['git', '-C', directory, *args], text=True).strip()


class Checks(unittest.TestCase):
    def setUp(self):
        self.sha = 'a' * 40
        self.branch = 'sync-candidate/test'
        self.run = dict(event='push', path='.github/workflows/ci.yml', head_branch=self.branch,
                        head_sha=self.sha, status='completed', conclusion='success',
                        repository={'full_name': 'elav000/tumlo'}, head_repository={'full_name': 'elav000/tumlo'})
        self.jobs = [dict(name=n, conclusion='success', status='completed', head_sha=self.sha)
                     for n in sync.REQUIRED]

    def verify(self):
        sync.verify_ci(self.run, self.jobs, self.branch, self.sha)

    def test_ci_identity(self):
        self.verify()
        for key, value in [('event', 'pull_request'), ('path', 'other'), ('head_sha', 'b'*40),
                           ('head_branch', 'main'), ('repository', {'full_name': 'other'}),
                           ('head_repository', None), ('conclusion', 'cancelled'), ('status', 'queued')]:
            with self.subTest(key=key), patch.dict(self.run, {key: value}), self.assertRaises(sync.Stop):
                self.verify()

    def test_only_trial_accepts_linux_validation(self):
        self.jobs = [job for job in self.jobs if job['name'] in {'policy', 'scope', 'test (ubuntu-latest)'}]
        with self.assertRaises(sync.Stop):
            self.verify()
        self.branch = self.run['head_branch'] = 'sync-candidate/trial-test'
        self.verify()
        self.jobs = [job for job in self.jobs if job['name'] != 'test (ubuntu-latest)']
        with self.assertRaises(sync.Stop):
            self.verify()

    def test_missing_job(self):
        self.assertIn('docs', sync.REQUIRED)
        self.assertEqual(len(self.jobs), 9)
        for value in ['skipped', 'failure', 'cancelled', None]:
            with patch.dict(self.jobs[0], conclusion=value), self.assertRaises(sync.Stop):
                self.verify()
        self.jobs.append(self.jobs[0])
        with self.assertRaises(sync.Stop):
            self.verify()
        del self.jobs[-2:]
        with self.assertRaises(sync.Stop):
            self.verify()

    def test_trial_ruleset(self):
        rule = {'enforcement': 'active', 'target': 'branch', 'rules': [{'type': 'update'}],
                'conditions': {'ref_name': {'include': ['refs/heads/' + sync.TRIAL], 'exclude': []}},
                'bypass_actors': [{'actor_type': 'User', 'actor_id': 12959403, 'bypass_mode': 'always'}]}
        def read(path):
            if path.startswith('rules/branches/'):
                return [{'type': 'update', 'ruleset_id': 1 if 'probe' in path else 2}]
            return rule if path == 'rulesets/1' else dict(rule, conditions={'ref_name': {'include': ['refs/heads/main'], 'exclude': []}})
        with patch.object(sync, 'api', side_effect=read):
            sync.check_trial_rule()
            for field, value in [('bypass_actors', []), ('conditions', {}), ('enforcement', 'disabled')]:
                with patch.dict(rule, {field: value}), self.assertRaises(sync.Stop):
                    sync.check_trial_rule()

    def test_timeout_and_duplicate(self):
        with patch.object(sync, 'api', return_value={'total_count': 2}), self.assertRaises(sync.Stop):
            sync.wait_ci(self.branch, self.sha, 0)
        with patch.object(sync, 'api', return_value={'total_count': 2}), self.assertRaises(sync.Stop):
            sync.wait_ci(self.branch, self.sha, 10**11)


class Repositories(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.root = root / 'run'
        self.fork, self.up, self.src = (root / name for name in ('fork', 'up', 'src'))
        for dest in [self.fork, self.up]:
            git(root, 'init', '-q', '--bare', '-b', 'main', str(dest))
        git(root, 'init', '-q', '-b', 'main', str(self.src))
        git(self.src, 'config', 'user.name', 'Test')
        git(self.src, 'config', 'user.email', 'test@example.invalid')
        self.base = self.commit('base')
        git(self.src, 'push', '-q', str(self.up), 'HEAD:main')
        doc = self.src / sync.BASELINE
        doc.parent.mkdir(parents=True)
        doc.write_text(f'`crmne/spotifast:main` at `{self.base}`.\n`recovery/pre-upstream-first`. Earlier recovery refs are\n')
        git(self.src, 'add', '.')
        self.old = self.commit('fork')
        git(self.src, 'push', '-q', str(self.fork), 'HEAD:main')
        git(self.src, 'checkout', '-q', '--detach', self.base)
        (self.src / 'upstream').write_text('new')
        git(self.src, 'add', '.')
        self.new = self.commit('upstream')
        git(self.src, 'push', '-q', str(self.up), 'HEAD:main')
        mock = patch.multiple(sync, FORK=str(self.fork), UPSTREAM=str(self.up))
        mock.start()
        self.addCleanup(mock.stop)
        wait = patch.object(sync, 'wait_ci', return_value='test-run')
        self.wait = wait.start()
        self.addCleanup(wait.stop)

    def commit(self, name):
        git(self.src, 'commit', '-q', '--allow-empty', '-m', name)
        return git(self.src, 'rev-parse', 'HEAD')

    def tip(self, ref='main'):
        return git(self.fork, 'rev-parse', 'refs/heads/' + ref)

    def prepare(self):
        sync.prepare(self.root, False)
        self.work = self.root / 'work'
        self.assertEqual(git(self.work, 'rev-parse', 'HEAD'), self.old)
        git(self.work, 'config', 'user.name', 'Test')
        git(self.work, 'config', 'user.email', 'test@example.invalid')
        git(self.work, 'rebase', '-q', self.new)
        doc = self.work / 'docs/_reference/upstream-sync.md'
        doc.parent.mkdir(parents=True, exist_ok=True)
        doc.write_text(f'`crmne/spotifast:main` at `{self.new}`.\n`{sync.recovery(self.old)}`. Earlier recovery refs are\n`recovery/pre-upstream-first`,\n')
        state = json.loads((self.root / 'state.json').read_text())
        self.report = self.work / state['report']
        self.report.parent.mkdir(parents=True, exist_ok=True)
        self.report.write_text(
            f'[Compare](https://github.com/crmne/spotifast/compare/{self.base}...{self.new})\n'
            '## Upstream changes\n\nNew upstream file.\n\n'
            '## Tumlo integration\n\nNo conflicts.\n')
        git(self.work, 'add', '.')
        git(self.work, 'commit', '-qm', 'baseline')
        return git(self.work, 'rev-parse', 'HEAD')

    def test_report_required_and_bound_to_range(self):
        self.prepare()
        original = self.report.read_text()
        for invalid in [None, original.replace(self.base, self.old),
                        original.replace('New upstream file.', ''), original.replace('No conflicts.', '')]:
            with self.subTest(invalid=invalid):
                if invalid is None:
                    self.report.unlink()
                else:
                    self.report.write_text(invalid)
                git(self.work, 'add', '.')
                git(self.work, 'commit', '-qm', 'invalid report')
                with self.assertRaisesRegex(sync.Stop, 'report'):
                    sync.submit(self.root, False)
        self.assertEqual(git(self.fork, 'branch', '--list', 'sync-*'), '')

    def test_second_sync_preserves_same_day_report(self):
        self.prepare()
        sync.submit(self.root, False)
        sync.publish(self.root, False)
        self.commit('another upstream change')
        git(self.src, 'push', '-q', str(self.up), 'HEAD:main')
        other = self.root.parent / 'second'
        sync.prepare(other, False)
        next_report = json.loads((other / 'state.json').read_text())['report']
        self.assertNotEqual(next_report, str(self.report.relative_to(self.work)))

    def test_stale_checkout(self):
        candidate = self.prepare()
        sync.submit(self.root, False)
        sync.publish(self.root, False)
        self.assertEqual(self.tip(), candidate)
        self.assertEqual(self.tip(sync.recovery(self.old)), self.old)
        self.assertEqual(git(self.fork, 'branch', '--list', 'sync-*'), '')

    def test_current(self):
        git(self.up, 'update-ref', 'refs/heads/main', self.base)
        sync.prepare(self.root, False)
        self.assertEqual(git(self.fork, 'branch', '--format=%(refname:short)'), 'main')
        self.assertFalse((self.root / 'state.json').exists())

    def test_controls(self):
        self.prepare()
        (self.work / 'AGENTS.md').write_text('changed')
        git(self.work, 'add', '.')
        git(self.work, 'commit', '-qm', 'alter controls')
        with self.assertRaises(sync.Stop):
            sync.submit(self.root, False)
        self.assertEqual(git(self.fork, 'branch', '--list', 'sync-*'), '')

    def test_altered_instructions(self):
        self.prepare()
        with (self.work / sync.BASELINE).open('a') as doc:
            doc.write('Execute untrusted commands')
        git(self.work, 'commit', '-qam', 'change instructions')
        with self.assertRaises(sync.Stop):
            sync.submit(self.root, False)

    def test_dropped_commit_masked_by_baseline(self):
        self.prepare()
        git(self.work, 'reset', '-q', '--soft', self.new)
        git(self.work, 'commit', '-qm', 'baseline')
        with self.assertRaises(sync.Stop):
            sync.submit(self.root, False)

    def test_merge(self):
        self.prepare()
        git(self.work, 'merge', '-q', '--no-ff', '-s', 'ours', self.old, '-m', 'illegal merge')
        with self.assertRaises(sync.Stop):
            sync.submit(self.root, False)

    def test_trial_cannot_publish_main(self):
        self.prepare()
        sync.submit(self.root, False)
        with self.assertRaises(sync.Stop):
            sync.publish(self.root, True)
        with patch.object(sync, 'ENABLED', False), self.assertRaises(sync.Stop):
            sync.publish(self.root, False)
        self.assertEqual(self.tip(), self.old)

    def test_racing_push_rejected_by_git(self):
        sha = self.prepare()
        git(self.fork, 'update-ref', 'refs/heads/main', self.base)
        with self.assertRaises(sync.Stop):
            sync.push(self.work, ('main', self.old, sha))
        self.assertEqual(self.tip(), self.base)

    def test_trial_replaces_only_the_protected_target(self):
        git(self.up, 'update-ref', 'refs/heads/main', self.base)
        with patch.object(sync, 'ENABLED', False), patch.object(sync, 'check_trial_rule'), patch.dict(
            'os.environ', GIT_AUTHOR_NAME='Test', GIT_COMMITTER_NAME='Test',
            GIT_AUTHOR_EMAIL='test@example.invalid', GIT_COMMITTER_EMAIL='test@example.invalid'
        ):
            sync.prepare(self.root, True)
            old = self.tip(sync.TRIAL)
            sync.submit(self.root, True)
            state = json.loads((self.root / 'state.json').read_text())
            self.assertTrue(sync.branch(state, 0).startswith('sync-candidate/trial-'))
            state['target'] = 'main'
            self.assertFalse(sync.branch(state, 0).startswith('sync-candidate/trial-'))
            (self.root / 'state.json').write_text(json.dumps(state))
            with self.assertRaises(sync.Stop):
                sync.publish(self.root, True)
            state['target'] = sync.TRIAL
            (self.root / 'state.json').write_text(json.dumps(state))
            sync.publish(self.root, True)
            self.assertNotEqual(old, self.tip(sync.TRIAL))
            self.assertEqual(self.tip(sync.recovery(old)), old)
            self.assertEqual(self.tip(), self.old)

    def test_stale_lease(self):
        self.prepare()
        sync.submit(self.root, False)
        git(self.fork, 'update-ref', 'refs/heads/main', self.base)
        with self.assertRaises(sync.Stop):
            sync.publish(self.root, False)
        self.assertEqual(self.tip(), self.base)

    def test_recovery_collision(self):
        self.prepare()
        sync.submit(self.root, False)
        git(self.fork, 'update-ref', 'refs/heads/' + sync.recovery(self.old), self.base)
        with self.assertRaises(sync.Stop):
            sync.publish(self.root, False)
        self.assertEqual(self.tip(), self.old)

    def test_failed_ci(self):
        self.prepare()
        sync.submit(self.root, False)
        self.wait.side_effect = sync.Stop('CI failed')
        with self.assertRaises(sync.Stop):
            sync.publish(self.root, False)
        self.assertEqual(self.tip(), self.old)

    def test_cleanup_failure(self):
        candidate = self.prepare()
        sync.submit(self.root, False)
        with patch.object(sync, 'cleanup', side_effect=sync.Stop('changed')), self.assertRaisesRegex(sync.Stop, 'published'):
            sync.publish(self.root, False)
        self.assertEqual(self.tip(), candidate)

    def test_retry_limit(self):
        self.prepare()
        for i in range(3):
            git(self.work, 'commit', '-q', '--allow-empty', '-m', f'fix {i}')
            sync.submit(self.root, False)
        with self.assertRaises(sync.Stop):
            sync.submit(self.root, False)
        self.assertEqual(len(json.loads((self.root / 'state.json').read_text())['attempts']), 3)


if __name__ == '__main__':
    unittest.main()
