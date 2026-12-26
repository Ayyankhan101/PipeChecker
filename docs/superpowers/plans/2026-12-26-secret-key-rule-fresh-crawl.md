# A fresh crawl to test the key rule (PC006)

Written and committed before any file is fetched. The user approved the crawl on 2026-12-26.

## Why

The key rule (`is_keyed_secret`: a value that is only a UUID or only 32 or more hex characters is flagged under a
credential-named key) was written after reading the real files we have. Its only real evidence is three tokens found
in those files. This crawl measures it on files from repositories it has never seen.

## What is fetched

Public CI files from GitHub, through `gh` code search, into `ml/data/fresh3/` (git-ignored):

- three kinds: GitHub Actions workflows (`.github/workflows/*.yml`), `.gitlab-ci.yml`, `.circleci/config.yml`;
- no forks, no private repositories, one file per repository (two for GitHub workflows);
- **only repositories that are in none of the earlier sets** (`ml/data/raw`, `ml/data/other/gitlab`,
  `ml/data/other/circleci`), and no file whose content equals an earlier file's;
- two samples, kept apart:
  - **broad**: up to 600 repositories of each kind, found with search words that the earlier crawls did not use;
  - **targeted**: up to 800 more repositories of each kind, found with words that name credentials
    (`CODECOV_TOKEN`, `API_KEY`, `SECRET_KEY`, ...). This sample has more literal credentials than CI files in
    general, on purpose: it is there to find enough alarms to read, not to say how common they are.

The search words are generic. Nothing about the user or this project is sent, beyond what `gh` sends to sign in.

## What is compared

Two builds of the real Rust code score every value the tool looks at:

- **before**: the shipped weights with the version fix only (commit `a822741`, the baseline of the earlier plan);
- **after**: the current code (commit `6ae810c`): the key rule, the `sha` name fix, trimming, placeholders.

A value counts once per kind of file (same key, length and masked preview), and values that also occur in the earlier
sets are left out and counted.

## Bars, fixed now

A reader labels every alarm that differs between the two builds, and every alarm of the "before" build (a random 150
if there are more), as one of: **credential** (looks like a live one), **dummy credential** (a test or example value
in a credential's place), **not a credential** (an ID, a hash, a name, anything else). The reader is a separate AI
agent that has not seen the rule's code or this conversation. It gets one file (`ml/data/fresh3/view.txt`): for each
alarm the key, the length, the masked preview and the lines around the value with every long word masked, in a fixed
random order. It is not told which build raised an alarm or why.

1. **The rule is right when it fires.** Of the distinct values that only the rule flags (path `keyed`), both samples
   together, at least 70% are a credential or a dummy credential. With fewer than 10 such values the answer is
   "too few to judge", and the counts are reported. This outcome is likely: the earlier 7,500 files held 4 such
   values.
2. **The rule does little harm.** In the broad sample, rule alarms labelled "not a credential" are at most 1 per
   1,000 files.
3. **Nothing else moved.** Alarms that the "after" build adds for another reason, or removes, are listed and read.
   More than 3 that are wrong is a failure of the change that caused them.

Reported, with no bar:

- how many values are only a UUID or hex, how many of them sit under credential names, and how many under names the
  rule does not cover look like credentials by their name (what the word list misses);
- the "before" build's alarms per 1,000 values in each kind of file, and how many of them are credentials: a reading
  of the whole detector on files it has never seen.

## What follows

- Bar 1 fails: the rule is narrowed or removed on `develop` before any release, and the pull request says so.
- Too few to judge: the rule stays and the docs keep saying that it is not proven on new files.
- Bars pass: the docs say so, with the counts.
- A change to the rule's word list that comes from reading these files is again "written after reading them" and
  must be described that way.

## Limits

- One reader, an AI agent. It does not know which build raised an alarm, but a key name with a UUID-length value
  still hints at the rule. The masked list stays in `ml/data/fresh3/view.txt` for a human reader.
- Files found through GitHub search are not a random sample of CI files: search returns what matches the words, and
  GitLab and CircleCI files on GitHub are mostly mirrors and small projects.
- No labelled positives: a secret that neither build flags is not found, apart from the name check above.
- Real values are never printed or committed: key names, lengths and masked previews only.

## Result (2026-12-26, after the crawl)

4,224 files (1,823 broad, 2,401 targeted), 4,103 parsed, 13,404 values not seen before. The rule adds 20 alarms; no
alarm is removed and none is added for another reason. Reader's labels for the 20: 17 credential, 3 dummy
credential, 0 not a credential.

- Bar 1: pass (20 of 20 are a credential or a dummy credential; 20 is above the 10 needed to judge).
- Bar 2: pass (0 wrong rule alarms in 1,823 broad files).
- Bar 3: pass (no other change).

So the rule stays as it is and the docs give the counts. What the bars do not show: 13 of the 20 are `CODECOV_TOKEN`
and 3 are `SONAR_TOKEN`; 19 are in the targeted sample; none is in a GitHub Actions file. Names the rule does not
cover that held bare IDs and look like credentials: `CYPRESS_RECORD_KEY`, `ENCRYPTION_KEY`, `ALOES_KEY`. The word
list was not changed. Details: `ml/README.md`, last section; counts: `ml/results/secret_fresh_crawl.json`.
