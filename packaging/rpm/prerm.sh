#!/bin/bash
if [ $1 -eq 0 ] ; then
  # Package removal, not upgrade
  systemctl --no-reload disable ruck.service > /dev/null 2>&1 || :
  systemctl stop ruck.service > /dev/null 2>&1 || :
fi
exit 0
