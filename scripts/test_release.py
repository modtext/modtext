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


if __name__ == "__main__":
    unittest.main()
