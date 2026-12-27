# A test of "the others stop" must not wait for a thread to start (#2450)

Four threads copied four folders, one with unreadable files, and the test
allowed 1500 of 6000 files to be copied. On a busy runner the thread in the
unreadable folder had not run yet when the others were done with most of
theirs, so there was no failure to stop at.

Making the first files slow did not help: the delay sat in the progress
callback, which runs under the lock that every thread needs to go on, so the
late thread waited even longer.

Now the first copied file, in whichever folder it is, removes the rest of its
own folder. The thread that is already running meets the failure next. The limit
is every file of the other three folders, which is what a copy that waits for
them would reach.
