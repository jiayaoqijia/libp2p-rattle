#!/bin/sh
# Runs the peer with real clients in a private network, which is the Kurtosis enclave
# `libp2p`, or the one that ENCLAVE names. It has to run on the machine with the proofs,
# which needs docker, kurtosis and jq.
#
#     tools/network/run.sh FOLDER [SECONDS]
#
# writes its logs to FOLDER. One peer listens, and the clients dial it. After the start,
# another dials each client alone, and one dials all of them for SECONDS (600). In the end
# the enclave is removed, unless KEEP is set.
export PATH="$PATH:$HOME/bin"
cd "$(dirname "$0")/../.." || exit 1
export ENCLAVE="${ENCLAVE:-libp2p}"
logs=$1
seconds=${2:-600}
peer=$PWD/bazel-bin/bin/peer/peer
[ -n "$logs" ] && [ -x "$peer" ] && mkdir -p "$logs" || exit 1
if docker ps --format '{{.Names}}' --filter "label=com.kurtosistech.enclave-name=$ENCLAVE" | grep -q .; then
    echo "there is an enclave named $ENCLAVE already"
    exit 1
fi
head -c 32 /dev/urandom > "$logs/key"
id=$("$peer" --key "$logs/key" --listen 9300 --seconds 0 | sed -n 's/.*this is //p')
sed "s/PEER/$id/" tools/network/network.yaml > "$logs/network.yaml"
"$peer" --key "$logs/key" --listen 9300 --seconds $((seconds + 600)) > "$logs/listens.txt" &
listens=$!
kurtosis run --enclave "$ENCLAVE" github.com/ethpandaops/ethereum-package \
    --args-file "$logs/network.yaml" > "$logs/kurtosis.txt" 2>&1 || exit 1
wrong=0
for client in lighthouse prysm teku nimbus lodestar; do
    "$peer" --messages 3 --seconds 120 "$(tools/network/addresses.sh "$client")" > "$logs/$client.txt"
    code=$?
    echo "$client: exit $code, $(grep -c ' block: ' "$logs/$client.txt") blocks"
    [ $code = 0 ] || wrong=1
done
"$peer" --seconds "$seconds" $(tools/network/addresses.sh) > "$logs/all.txt" &
all=$!
sleep $((seconds - 20))
# What the clients say of the peer that has dialed them.
other=$(sed -n 's/.*this is //p' "$logs/all.txt")
for address in $(tools/network/addresses.sh); do
    ip=$(echo "$address" | cut -d/ -f3)
    case $address in */tcp/13000/*) http=3500 ;; *) http=4000 ;; esac
    curl -s "http://$ip:$http/eth/v1/node/peers/$other" | jq -c .data
done | tee "$logs/seen.txt"
wait $all
echo "all: exit $?"
tail -8 "$logs/all.txt"
kill $listens
echo "listens: $(grep -c ' block: ' "$logs/listens.txt") blocks, from $(grep -o 'from 16U.*' "$logs/listens.txt" | sort -u | wc -l) nodes"
[ -n "$KEEP" ] || kurtosis enclave rm -f "$ENCLAVE"
exit $wrong
