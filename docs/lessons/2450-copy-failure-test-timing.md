# A test of "the others stop" must make sure one has failed (#2450)

Four threads copied four folders, one with unreadable files, and the test
allowed 1500 of 6000 files to be copied. On a busy runner the thread in the
unreadable folder had not run yet when the others were done with most of
theirs: there was no failure to stop at, and a release waited on it.

Raising the limit would only move the odds. The first files now take a moment
each, so every thread runs before many are copied.
