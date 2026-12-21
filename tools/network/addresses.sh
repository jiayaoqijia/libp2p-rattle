#!/bin/sh
# Prints the multiaddresses of the consensus nodes in the enclave `libp2p`, or the one that
# ENCLAVE names, or only of those with this name: addresses.sh prysm
docker ps --filter "label=com.kurtosistech.enclave-name=${ENCLAVE:-libp2p}" --format '{{.Names}}' |
    grep -E "^cl-[0-9]+-${1:-}" | sort | while read -r container; do
    ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$container")
    http=4000 tcp=9000
    case $container in *prysm*) http=3500 tcp=13000 ;; esac
    id=$(curl -s "http://$ip:$http/eth/v1/node/identity" | jq -r .data.peer_id)
    echo "/ip4/$ip/tcp/$tcp/p2p/$id"
done
