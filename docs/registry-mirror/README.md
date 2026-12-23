# Knacksack registry mirror

This repository keeps a public Git history of the registry's signed metadata, key list, and snapshot.
Every 30 minutes it pulls the files over HTTPS and verifies them with the public roots pinned in this repository.
A failed Mirror run lists the alert in its Actions log. Check the Verify and record step.
A run with an expiry or age warning can still record verified files. A failed check leaves the last verified commit in place.
Protect `main` from force pushes and deletion while allowing the workflow token to push verified updates.
