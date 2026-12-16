#!/bin/bash
rm -f /usr/share/ruck
find /usr/share/ruck-* -empty -type d -delete
ln -s /usr/share/ruck-* /usr/share/ruck
exit 0
