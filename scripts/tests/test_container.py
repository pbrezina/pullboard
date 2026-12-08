"""Container tooling checks; never start services or access user credentials."""
import configparser
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
QUADLET = ROOT / 'deploy/systemd/pullboard.container'
CA_HELPER = ROOT / 'scripts/prepare-ca-bundle.sh'
CA_CANDIDATES = [
    '/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem',
    '/etc/ssl/certs/ca-certificates.crt',
    '/etc/ssl/ca-bundle.pem',
    '/etc/ssl/cert.pem',
]
CA_PRESTART = (
    '/bin/sh "%h/.config/pullboard/prepare-ca-bundle.sh" '
    '"%h/.config/pullboard/ca" ' + ' '.join(CA_CANDIDATES)
)
GENERATOR = next((path for path in [
    '/usr/lib/systemd/system-generators/podman-system-generator',
    '/usr/libexec/podman/quadlet',
    '/usr/lib/podman/quadlet',
] if os.access(path, os.X_OK)), None)


class ContainerRunTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='pullboard-tooling-')
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        for name in ['podman', 'docker']:
            engine = self.directory / name
            engine.write_text('''#!/usr/bin/env python3
import json
from pathlib import Path
import sys
if sys.argv[1:] == ['--version']:
    print(Path(sys.argv[0]).name + ' version 6.0.0')
else:
    print(json.dumps(sys.argv[1:]))
''')
            engine.chmod(0o700)
        self.environment = dict(os.environ, PATH=str(self.directory) + os.pathsep + os.environ['PATH'])

    def helper(self, *arguments):
        return subprocess.run(
            ['sh', str(ROOT / 'scripts/container-run.sh'), *arguments],
            cwd=ROOT, env=self.environment, capture_output=True, text=True,
        )

    def test_helper_defaults_to_loopback_3333_and_hardened_podman(self):
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        arguments = json.loads(result.stdout)
        self.assertEqual(arguments[arguments.index('-p') + 1], '127.0.0.1:3333:8080')
        for option in ['--read-only', '--cap-drop=ALL', '--security-opt=no-new-privileges',
                       '--userns=keep-id']:
            self.assertIn(option, arguments)
        self.assertEqual(arguments[arguments.index('--user') + 1], f'{os.getuid()}:{os.getgid()}')
        self.assertEqual(arguments[arguments.index('--tmpfs') + 1],
                         '/data:rw,nosuid,nodev,noexec,size=64m,mode=0700,U')
        self.assertEqual(arguments[-1], 'localhost/pullboard:latest')
        self.assertNotIn('-v', arguments)

    @unittest.skipUnless(shutil.which('make'), 'GNU Make unavailable')
    def test_make_run_uses_the_same_default_mapping(self):
        environment = self.environment.copy()
        for variable in ['PORT', 'MAKEFLAGS', 'MFLAGS']:
            environment.pop(variable, None)
        result = subprocess.run(
            ['make', '--no-print-directory', '-s', 'run',
             f'CONTAINER_ENGINE={self.directory / "podman"}',
             'IMAGE=localhost/pullboard:test', 'CONFIG=', 'RUN_NAME='],
            cwd=ROOT, env=environment, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        arguments = json.loads(result.stdout)
        self.assertEqual(arguments[arguments.index('-p') + 1], '127.0.0.1:3333:8080')

    @unittest.skipUnless(shutil.which('make') and shutil.which('git'), 'Make/Git unavailable')
    def test_make_image_passes_git_or_explicit_build_metadata(self):
        described = subprocess.check_output(
            ['git', 'describe', '--tags', '--match', 'v[0-9]*', '--always', '--abbrev=12'],
            cwd=ROOT, text=True,
        ).strip()
        environment = self.environment.copy()
        for variable in ['BUILD_VERSION', 'MAKEFLAGS', 'MFLAGS']:
            environment.pop(variable, None)
        for supplied in [None, 'v1.2.3-4-g0123456789ab']:
            with self.subTest(supplied=supplied):
                command = ['make', '--no-print-directory', '-s', 'image',
                           f'CONTAINER_ENGINE={self.directory / "podman"}',
                           'IMAGE=localhost/pullboard:test']
                if supplied:
                    command.append('BUILD_VERSION=' + supplied)
                result = subprocess.run(command, cwd=ROOT, env=environment,
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                arguments = json.loads(result.stdout)
                self.assertEqual(arguments[0], 'build')
                self.assertEqual(arguments[arguments.index('--build-arg') + 1],
                                 'PULLBOARD_BUILD_VERSION=' + (supplied or described))

    def test_custom_port_and_read_only_config_with_spaces(self):
        config = self.directory / 'local config.yaml'
        config.write_text('jira: null\nforges: []\n')
        config.chmod(0o600)
        result = self.helper('podman', 'localhost/pullboard:test', str(config), '8090', 'test-name')
        self.assertEqual(result.returncode, 0, result.stderr)
        arguments = json.loads(result.stdout)
        self.assertEqual(arguments[arguments.index('-p') + 1], '127.0.0.1:8090:8080')
        self.assertEqual(arguments[arguments.index('-v') + 1], f'{config}:/app/config.yaml:ro,Z')
        self.assertEqual(arguments[arguments.index('--name') + 1], 'test-name')
        self.assertEqual(arguments[-1], 'localhost/pullboard:test')

    def test_existing_docker_helper_still_maps_tmpfs_ownership(self):
        result = self.helper('docker')
        self.assertEqual(result.returncode, 0, result.stderr)
        arguments = json.loads(result.stdout)
        self.assertNotIn('--userns=keep-id', arguments)
        self.assertEqual(arguments[arguments.index('-p') + 1], '127.0.0.1:3333:8080')
        self.assertEqual(arguments[arguments.index('--tmpfs') + 1],
                         f'/data:rw,nosuid,nodev,noexec,size=64m,uid={os.getuid()},gid={os.getgid()},mode=0700')

    def test_missing_config_fails_without_running_container(self):
        result = self.helper('podman', 'localhost/pullboard:test', str(self.directory / 'missing.yaml'))
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, '')
        self.assertIn('Configuration file does not exist.', result.stderr)


class CaBundleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='pullboard-ca-')
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.destination = self.directory / 'config with spaces' / 'ca'
        self.target = self.destination / 'ca-certificates.crt'
        self.candidates = [self.directory / f'bundle-{index}' for index in range(4)]
        self.environment = dict(os.environ)

    def helper(self, candidates=None):
        return subprocess.run(
            ['sh', str(CA_HELPER), str(self.destination),
             *map(str, self.candidates if candidates is None else candidates)],
            env=self.environment, capture_output=True, text=True, timeout=10,
        )

    def test_each_candidate_can_supply_the_bundle(self):
        for index, candidate in enumerate(self.candidates):
            with self.subTest(location=CA_CANDIDATES[index]):
                candidate.write_bytes(b'synthetic public trust bundle\n')
                result = self.helper()
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, '')
                self.assertEqual(self.target.read_bytes(), candidate.read_bytes())
                self.assertEqual(self.target.stat().st_mode & 0o777, 0o644)
                self.assertEqual(self.destination.stat().st_mode & 0o777, 0o700)
                candidate.unlink()

    def test_first_readable_nonempty_regular_bundle_wins(self):
        self.candidates[0].touch()
        self.candidates[1].mkdir()
        self.candidates[2].write_text('first usable bundle\n')
        self.candidates[3].write_text('later bundle\n')
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.target.read_bytes(), self.candidates[2].read_bytes())
        self.candidates[0].write_text('preferred bundle\n')
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.target.read_bytes(), self.candidates[0].read_bytes())

    @unittest.skipIf(os.geteuid() == 0, 'root bypasses unreadable-file permissions')
    def test_unreadable_bundle_is_skipped(self):
        self.candidates[0].write_text('unreadable bundle\n')
        self.candidates[0].chmod(0)
        self.addCleanup(self.candidates[0].chmod, 0o600)
        self.candidates[1].write_text('readable bundle\n')
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.target.read_bytes(), self.candidates[1].read_bytes())

    def test_system_bundle_symlinks_are_allowed_and_refresh_on_every_run(self):
        self.candidates[0].symlink_to(self.candidates[1])
        self.candidates[1].write_text('old system trust\n')
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.target.read_text(), 'old system trust\n')
        self.candidates[1].write_text('new system trust\n')
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.target.read_text(), 'new system trust\n')
        self.assertFalse(self.target.is_symlink())

    def test_existing_ca_directory_is_kept_private(self):
        self.candidates[0].write_text('system trust\n')
        self.destination.mkdir(parents=True)
        self.destination.chmod(0o777)
        result = self.helper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.destination.stat().st_mode & 0o777, 0o700)

    def test_missing_or_empty_bundles_fail_without_creating_a_directory(self):
        self.candidates[0].touch()
        result = self.helper()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('No readable, nonempty system CA bundle found', result.stderr)
        self.assertFalse(self.destination.exists())

    def test_missing_bundles_never_silently_reuse_a_stale_copy(self):
        self.destination.mkdir(parents=True)
        self.target.write_text('previous trust\n')
        result = self.helper()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.target.read_text(), 'previous trust\n')

    def test_copy_permission_and_publication_failures_preserve_the_previous_copy(self):
        commands = self.directory / 'commands'
        commands.mkdir()
        self.environment['PATH'] = str(commands) + os.pathsep + os.environ['PATH']
        self.candidates[0].write_text('new trust\n')
        self.destination.mkdir(parents=True)
        self.target.write_text('previous trust\n')
        for command in ['mktemp', 'cat', 'chmod', 'mv']:
            with self.subTest(command=command):
                fake = commands / command
                fake.write_text('#!/bin/sh\nexit 1\n')
                fake.chmod(0o700)
                result = self.helper()
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.target.read_text(), 'previous trust\n')
                self.assertEqual(list(self.destination.iterdir()), [self.target])
                fake.unlink()

    def test_unwritable_destination_fails(self):
        self.candidates[0].write_text('system trust\n')
        self.destination.parent.mkdir()
        self.destination.write_text('not a directory\n')
        result = self.helper()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.destination.read_text(), 'not a directory\n')

    def test_directory_and_output_symlinks_are_not_followed(self):
        self.candidates[0].write_text('system trust\n')
        self.destination.parent.mkdir()
        outside = self.directory / 'outside'
        outside.mkdir()
        self.destination.symlink_to(outside, target_is_directory=True)
        result = self.helper()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(list(outside.iterdir()), [])
        self.destination.unlink()
        self.destination.mkdir()
        other_file = outside / 'unrelated'
        other_file.write_text('unrelated user data\n')
        self.target.symlink_to(other_file)
        result = self.helper()
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue(self.target.is_symlink())
        self.assertEqual(other_file.read_text(), 'unrelated user data\n')


class QuadletTests(unittest.TestCase):
    def assert_container_command(self, command):
        arguments = []
        for argument in shlex.split(command):
            # Podman 4.x emits --user=UID:GID; newer generators split the value.
            arguments.extend(argument.split('=', 1) if argument.startswith('--') else [argument])
        self.assertEqual(arguments[arguments.index('--pull') + 1], 'never')
        self.assertEqual(arguments[arguments.index('--name') + 1], 'pullboard')
        self.assertEqual(arguments[arguments.index('--publish') + 1], '127.0.0.1:3333:8080')
        self.assertEqual(arguments[arguments.index('--user') + 1], '%U:%G')
        self.assertEqual(arguments[arguments.index('--network') + 1],
                         'pasta:--dns-host,127.0.0.53')
        self.assertEqual(arguments[arguments.index('--dns') + 1], '169.254.1.1')
        self.assertEqual(arguments.count('--dns'), 1)

    def test_generated_command_accepts_split_and_equals_options(self):
        for separator in [' ', '=']:
            with self.subTest(separator=separator):
                self.assert_container_command(
                    f'/usr/bin/podman run --name{separator}pullboard --pull{separator}never '
                    f'--publish{separator}127.0.0.1:3333:8080 --user{separator}%U:%G '
                    f'--network{separator}pasta:--dns-host,127.0.0.53 '
                    f'--dns{separator}169.254.1.1 '
                    'ghcr.io/pbrezina/pullboard:latest')

    def test_graphical_session_policy_and_no_keyring_integration(self):
        unit = configparser.ConfigParser(interpolation=None, strict=False)
        unit.optionxform = str
        unit.read(QUADLET)
        counts = {}
        section = None
        for line in QUADLET.read_text().splitlines():
            if line.startswith('['):
                section = line
            elif '=' in line and not line.startswith('#'):
                key = (section, line.split('=', 1)[0])
                counts[key] = counts.get(key, 0) + 1
        # Only volumes may repeat; ConfigParser must not hide additional bus env
        # or pre-start commands behind its last-value representation.
        self.assertEqual(
            {key: count for key, count in counts.items() if count > 1},
            {('[Container]', 'Volume'): 2},
        )
        self.assertEqual(unit.sections(), ['Unit', 'Container', 'Service', 'Install'])
        self.assertEqual(dict(unit['Unit']), {
            'Description': 'PullBoard local dashboard',
            'PartOf': 'graphical-session.target',
            'AssertPathExists': '%h/.config/pullboard/config.yaml',
            'Requires': 'pullboard-update.service',
            'After': 'pullboard-update.service',
        })
        self.assertEqual(dict(unit['Install']), {'WantedBy': 'graphical-session.target'})
        self.assertEqual(dict(unit['Service']), {
            'ExecStartPre': CA_PRESTART,
            'Restart': 'on-failure', 'RestartSec': '10', 'TimeoutStartSec': '900',
        })
        # An exact allowlist also guards against adding session bus mounts/env or auto-update timers.
        self.assertEqual(dict(unit['Container']), {
            'ContainerName': 'pullboard',
            'Image': 'ghcr.io/pbrezina/pullboard:latest',
            'Pull': 'never',
            'Network': 'pasta:--dns-host,127.0.0.53',
            'DNS': '169.254.1.1',
            'PublishPort': '127.0.0.1:3333:8080',
            'Volume': '%h/.config/pullboard/ca/ca-certificates.crt:/etc/ssl/certs/ca-certificates.crt:ro,Z',
            'Environment': 'SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt',
            'UserNS': 'keep-id', 'User': '%U', 'Group': '%G',
            'ReadOnly': 'true', 'DropCapability': 'all', 'NoNewPrivileges': 'true',
            'Tmpfs': '/data:rw,nosuid,nodev,noexec,size=64m,mode=0700,U',
        })
        self.assertEqual(
            [line.removeprefix('Volume=') for line in QUADLET.read_text().splitlines()
             if line.startswith('Volume=')],
            ['%h/.config/pullboard/config.yaml:/app/config.yaml:ro,Z',
             '%h/.config/pullboard/ca/ca-certificates.crt:/etc/ssl/certs/ca-certificates.crt:ro,Z'],
        )

    @unittest.skipUnless(GENERATOR, 'Podman Quadlet generator unavailable')
    def test_generator_emits_graphical_session_service(self):
        with tempfile.TemporaryDirectory(prefix='pullboard-generator-') as temporary:
            output = Path(temporary)
            result = subprocess.run(
                [GENERATOR, '--user', temporary, temporary, temporary],
                env=dict(os.environ, QUADLET_UNIT_DIRS=str(QUADLET.parent)),
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            service = output / 'pullboard.service'
            self.assertTrue(service.is_file(), result.stderr)
            self.assertTrue((output / 'graphical-session.target.wants/pullboard.service').is_symlink())
            self.assertFalse((output / 'default.target.wants').exists())
            generated = service.read_text()
            command = next(line.removeprefix('ExecStart=') for line in generated.splitlines()
                           if line.startswith('ExecStart='))
            self.assert_container_command(command)
            for volume in [
                '%h/.config/pullboard/config.yaml:/app/config.yaml:ro,Z',
                '%h/.config/pullboard/ca/ca-certificates.crt:/etc/ssl/certs/ca-certificates.crt:ro,Z',
            ]:
                self.assertIn(volume, shlex.split(command))
            self.assertIn('SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt', command)
            self.assertIn('ExecStartPre=' + CA_PRESTART, generated)
            self.assertIn('PartOf=graphical-session.target', generated)
            self.assertIn('Requires=pullboard-update.service', generated)
            self.assertIn('After=pullboard-update.service', generated)
            self.assertNotIn('DBUS_SESSION_BUS_ADDRESS', generated)

    def test_update_service_is_a_stable_nonrecursive_user_oneshot(self):
        unit = configparser.ConfigParser(interpolation=None)
        unit.optionxform = str
        unit.read(ROOT / 'deploy/systemd/pullboard-update.service')
        self.assertEqual(dict(unit['Service']), {
            'Type': 'oneshot',
            'ExecStart': '%h/.config/pullboard/pullboard-update',
            'TimeoutStartSec': '900', 'UMask': '0077',
        })
        self.assertNotIn('Requires', unit['Unit'])
        self.assertNotIn('After', unit['Unit'])


if __name__ == '__main__':
    unittest.main()
