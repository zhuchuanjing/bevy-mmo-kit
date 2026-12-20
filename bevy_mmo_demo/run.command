#!/bin/sh
set -eu
cd "$(dirname "$0")"
exec cargo run --release -p bevy_mmo_demo
