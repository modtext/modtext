"""Tests of the release driver: what it selects, in what order, and that it fails closed."""
import unittest
from unittest.mock import patch
import urllib.error

import release


def package(name, publish=None, dependencies=(), version="0.1.0"):
    return dict(id=name, name=name, version=version, publish=publish,
                dependencies=list(dependencies))


def metadata(*packages):
    return dict(workspace_members=[p["id"] for p in packages], packages=list(packages))


def path_dependency(name, kind=None, req="^0.1.0"):
    return dict(name=name, path=f"/checkout/{name}", kind=kind, req=req)


class PlanTests(unittest.TestCase):
    def test_a_crate_follows_what_it_depends_on(self):
        schema = package("modtext-schema")
        modtext = package("modtext", dependencies=[path_dependency("modtext-schema")])
        names = [p["name"] for p in release.plan(metadata(modtext, schema))]
        self.assertEqual(names, ["modtext-schema", "modtext"])

    def test_what_is_not_published_is_not_planned(self):
        private = package("consumer", publish=[])
        names = [p["name"] for p in release.plan(metadata(private, package("modtext-schema")))]
        self.assertEqual(names, ["modtext-schema"])

    def test_selection_does_not_add_other_crates(self):
        schema = package("modtext-schema")
        modtext = package("modtext", dependencies=[path_dependency("modtext-schema")])
        only = release.plan(metadata(modtext, schema), only=["modtext"])
        self.assertEqual([p["name"] for p in only], ["modtext"])
        without = release.plan(metadata(modtext, schema), exclude=["modtext"])
        self.assertEqual([p["name"] for p in without], ["modtext-schema"])

    def test_unknown_names_and_empty_selections_are_refused(self):
        with self.assertRaises(ValueError):
            release.plan(metadata(package("modtext")), only=["nonesuch"])
        with self.assertRaises(ValueError):
            release.plan(metadata(package("modtext")), exclude=["modtext"])

    def test_a_dependency_which_cannot_be_published_is_refused(self):
        private = package("private", publish=[])
        modtext = package("modtext", dependencies=[path_dependency("private")])
        with self.assertRaises(ValueError):
            release.plan(metadata(modtext, private))

    def test_a_cycle_is_refused(self):
        one = package("one", dependencies=[path_dependency("two")])
        two = package("two", dependencies=[path_dependency("one")])
        with self.assertRaises(ValueError):
            release.plan(metadata(one, two))


class RegistryTests(unittest.TestCase):
    def test_status_tells_unpublished_published_and_yanked_apart(self):
        packages = [package("absent"), package("live"), package("withdrawn")]
        versions = {"0.1.0": {"yanked": False}}
        record = release.release_status(
            packages,
            lambda name: {} if name == "absent" else {"0.1.0": {"yanked": name == "withdrawn"}})
        self.assertEqual([e["status"] for e in record["packages"].values()],
                         ["unpublished", "published", "yanked"])
        self.assertEqual(versions["0.1.0"]["yanked"], False)

    def test_only_not_found_means_unpublished(self):
        def answer(code):
            return urllib.error.HTTPError("https://index.crates.io", code, "", {}, None)
        with patch("urllib.request.urlopen", side_effect=answer(404)):
            self.assertEqual(release.registry_versions("modtext"), {})
        with patch("urllib.request.urlopen", side_effect=answer(503)):
            with self.assertRaises(RuntimeError):
                release.registry_versions("modtext")
        with patch("urllib.request.urlopen", side_effect=urllib.error.URLError("offline")):
            with self.assertRaises(RuntimeError):
                release.registry_versions("modtext")

    def test_a_dependency_left_out_must_already_be_published(self):
        schema = package("modtext-schema")
        modtext = package("modtext", dependencies=[path_dependency("modtext-schema")])
        everything = metadata(modtext, schema)
        with self.assertRaises(ValueError):
            release.check_external_dependencies([modtext], everything, lambda name: {})
        with self.assertRaises(ValueError):
            release.check_external_dependencies(
                [modtext], everything, lambda name: {"0.1.0": {"yanked": True}})
        release.check_external_dependencies(
            [modtext], everything, lambda name: {"0.1.0": {"yanked": False}})

    def test_only_a_dated_rate_limit_is_waited_for(self):
        self.assertIsNone(release.rate_limit_delay("error: failed to publish: status 500"))
        self.assertIsNone(release.rate_limit_delay("status 429 Too Many Requests"))
        dated = ("status 429 Too Many Requests: Please try again after "
                 "Tue, 01 Jan 2030 00:00:00 GMT or email help@crates.io")
        self.assertGreater(release.rate_limit_delay(dated), 0)


class PublishingTests(unittest.TestCase):
    """Drives main with everything which touches the world replaced."""

    def drive(self, *argv):
        schema = package("modtext-schema")
        published, gates = [], []

        def run(*args, capture=False):
            if args[:2] == ("cargo", "metadata"):
                return release.json.dumps(metadata(schema))
            if args[:2] == ("git", "status"):
                return ""
            if args[:2] == ("git", "branch"):
                return "main\n"
            if args[:2] == ("git", "rev-parse"):
                return "abc123\n"
            if args[0].endswith("check-release.sh"):
                gates.append(args)
                return ""
            return ""

        with patch.object(release, "run", run), \
                patch.object(release, "registry_versions", lambda name: {}), \
                patch.object(release, "publish_with_retry", lambda name, head: published.append(name)), \
                patch.object(release, "wait_for_version", lambda *a: None), \
                patch.object(release, "print_release_status", lambda packages: None), \
                patch.object(release.subprocess, "run",
                             lambda *a, **k: release.subprocess.CompletedProcess(a, 1, "", "")), \
                patch("builtins.print"):
            release.main(list(argv))
        return published, gates

    def test_nothing_is_published_unless_asked_for_by_name(self):
        for argv in ([], ["--dry-run"], ["--skip-gates"]):
            published, _ = self.drive(*argv)
            self.assertEqual(published, [], argv)

    def test_the_default_still_runs_the_checks(self):
        _, gates = self.drive()
        self.assertEqual(len(gates), 1)

    def test_publishing_takes_the_whole_flag(self):
        published, gates = self.drive(release.PUBLISH_FLAG)
        self.assertEqual(published, ["modtext-schema"])
        self.assertEqual(len(gates), 1)
        self.assertEqual(release.PUBLISH_FLAG, "--i-know-what-i-am-doing")
        # No shorter spelling of it is accepted, and nor is it combined with a dry run.
        for argv in (["--i-know"], ["--publish"], ["-y"], ["--dry-run", release.PUBLISH_FLAG]):
            with self.assertRaises(SystemExit), patch("sys.stderr"):
                self.drive(*argv)


if __name__ == "__main__":
    unittest.main()
