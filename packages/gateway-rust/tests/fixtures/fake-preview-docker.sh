#!/bin/bash
set -eu
if [[ "$5" == build ]]; then
    [[ "$#" == 10 && "$1" == --config && "$2" == "$(dirname "$(pwd -P)")/config" ]]
    [[ "$3" == --host && "$4" == 'unix:///run/jait preview/docker.sock' ]]
    [[ "$6" == -t && "$7" == jait/sandbox-browser:recovery-v3 && "$8" == -f && "$9" == - && "${10}" == . ]]
    [[ -z "${DOCKER_HOST+x}${DOCKER_CONTEXT+x}${DOCKER_CONFIG+x}${HOME+x}${HTTPS_PROXY+x}" ]]
    shopt -s dotglob nullglob
    contents=(* "$2"/*)
    [[ ${#contents[@]} == 0 ]]
    /usr/bin/cmp - "${BASH_SOURCE[0]%/*}/../../src/security/sandbox_browser.dockerfile"
    mkdir -- "$2/buildx"
    if [[ -e ../../../wait-for-build ]]; then
        printf '%s' "$$" > ../../../image-build.pid
        exec /bin/sleep 30
    fi
    if [[ -e ../../../fail-build ]]; then
        printf 'image build failed\n' >&2
        exit 29
    fi
    printf 'image built\n'
    exit 0
fi
[ "$1" = '--config' ]
[ "$2" = "$(pwd -P)" ]
[ ! -e config.json ]
[ "$3" = '--host' ]
[ "$4" = 'unix:///run/jait preview/docker.sock' ]
[ -z "${DOCKER_HOST+x}${DOCKER_CONTEXT+x}${DOCKER_CONFIG+x}${HOME+x}${HTTPS_PROXY+x}" ]
if [[ "$5" == exec ]]; then
    [[ "$#" == 14 && "$6" == --interactive && "$7" == --user && "$8" == 65534:65534 ]]
    [[ "$9" =~ ^[a-f0-9]{64}$ && "${10}" == /usr/bin/socat ]]
    [[ "${11}" == -t && "${12}" == 1 && "${13}" == STDIO ]]
    [[ "${14}" == UNIX-CONNECT:/tmp/jait-preview-control/rfb.sock ]]
    case "$9" in
        a*)
            printf 'RFB 003.008\n'
            IFS= read -r version
            [[ "$version" == 'RFB 003.008' ]]
            printf '\001\001'
            if IFS= read -r line; then exit 71; fi
            ;;
        b*) printf 'BAD 003.008\n' ;;
        c*) exec /bin/sleep 30 ;;
        *) exit 72 ;;
    esac
    exit 0
fi
if [[ "$5" == start && "$#" == 8 ]]; then
    [[ "$6" == --attach && "$7" == --interactive ]]
    printf '%s' "$$" > child.pid
    /usr/bin/head -c 262145 /dev/zero >&2
    # serde_json uses sorted or insertion order depending on enabled features.
    IFS= read -r -d '' request
    [[ "$request" == '{"id":1,"method":"Browser.getVersion","params":{}}' ||
        "$request" == '{"method":"Browser.getVersion","params":{},"id":1}' ]]
    case "$8" in
        a*)
            printf '%s\0%s' '{"method":"Target.targetCreated","params":{}}' '{"id":1,"res'
            /bin/sleep 0.02
            printf '%s\0' 'ult":{"protocolVersion":"1.3"}}'
            IFS= read -r -d '' request
            [[ "$request" == '{"id":2,"method":"Browser.getVersion","params":{}}' ||
                "$request" == '{"method":"Browser.getVersion","params":{},"id":2}' ]]
            printf '%s\0' '{"id":2,"result":{"protocolVersion":"1.3"}}'
            # Keep the fake attached client open until the lease closes stdin.
            if IFS= read -r -d '' request; then exit 69; fi
            ;;
        b*) /usr/bin/head -c 262145 /dev/zero | /usr/bin/tr '\000' 'x' ;;
        c*) printf '%s\0' '{"id":2,"result":{"protocolVersion":"1.3"}}' ;;
        d*) printf '%s' '{"id":1' ;;
        e*) exec /bin/sleep 30 ;;
        f*)
            printf '%s\0' '{"id":1,"result":{"protocolVersion":"1.3"}}'
            printf '%s\0' '{"sessionId":"page","method":"Page.lifecycleEvent","params":{"name":"DOMContentLoaded","frameId":"main","loaderId":"document"}}'
            printf '%s\0' '{"id":1,"sessionId":"page","method":"Page.lifecycleEvent","params":{"name":"DOMContentLoaded","frameId":"main","loaderId":"other"}}'
            ;;
        *) exit 70 ;;
    esac
    exit 0
fi
if read -r line; then exit 67; fi
case "$5" in
    inspect) printf '%s' "$6" ;;
    create) /usr/bin/head -c 262145 /dev/zero ;;
    start) exec /bin/sleep 30 ;;
    rm) printf 'No such container\n' >&2; exit 1 ;;
    *) exit 68 ;;
esac
