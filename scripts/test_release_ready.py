import unittest

from release_ready import unpublished_dependencies


class ReleaseReadinessTests(unittest.TestCase):
    def test_optional_git_dependencies_without_versions_block_release(self):
        metadata = {
            "packages": [{"dependencies": [
                {
                    "name": "pending",
                    "kind": None,
                    "optional": True,
                    "source": "git+https://example.invalid/pending",
                    "req": "*",
                }
            ]}]
        }
        self.assertEqual(unpublished_dependencies(metadata), ["pending"])

    def test_versioned_dependencies_and_git_dev_dependencies_allow_packaging(self):
        metadata = {
            "packages": [{"dependencies": [
                {"name": "registry", "kind": None, "source": "registry+index", "req": "^1.0"},
                {"name": "versioned", "kind": "build", "source": None, "req": "^1.0"},
                {"name": "dev", "kind": "dev", "source": "git+https://example.invalid/dev", "req": "*"},
            ]}]
        }
        self.assertEqual(unpublished_dependencies(metadata), [])


if __name__ == "__main__":
    unittest.main()
