## Approach

Use the composed gateway's isolated provider and saved run from the existing
abrupt-restart case. Read the interrupted attempt through the owner API, restart
the fixture once more and compare the public attempt record. Submit an empty
resume request before the existing explicit retry and compare the attempt
record again. Keep the existing owner and cross-account assertions.
