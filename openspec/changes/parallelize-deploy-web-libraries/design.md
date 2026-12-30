Compile shared and ui-shared together. Both api-client and screen-share import shared, so compile them together after the first pair succeeds. Use the existing deployment CPU and memory budget. At one job, retain the previous order. Wait for both children to settle before reporting failure so cleanup cannot race a writer.

Two serial trials took 7.65 and 7.55 seconds. Two paired trials took 4.78 and 5.13 seconds. All four emitted the same aggregate file hash in the scratch workspace.
