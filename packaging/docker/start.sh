#!/bin/bash

# Start rock
echo "Starting rock..."
mkdir -p $ROCK_HOME/logs
exec /usr/share/rock/bin/rock
