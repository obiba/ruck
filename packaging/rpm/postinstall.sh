#!/bin/bash
# Install RServe via R
# prepare R packages install location (not managed by RPM)
mkdir -p /var/lib/ruck/R/library
# Rserve package
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(Rserve, quietly = TRUE))) { install.packages('Rserve', repos = 'https://www.rforge.net/') }"
# utility packages
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(jsonlite, quietly = TRUE))) { install.packages('jsonlite', repos = 'https://cloud.r-project.org/') }"
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(unixtools, quietly = TRUE))) { install.packages('unixtools', repos = 'https://www.rforge.net/') }"
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(remotes, quietly = TRUE))) { install.packages('remotes', repos = 'https://cloud.r-project.org/') }"
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(BiocManager, quietly = TRUE))) { install.packages('BiocManager', repos = 'https://cloud.r-project.org/') }"
# additional packages
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(sqldf, quietly = TRUE))) { install.packages('sqldf', repos = 'https://cloud.r-project.org/') }"
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(haven, quietly = TRUE))) { install.packages('haven', repos = 'https://cloud.r-project.org/') }"
Rscript -e ".libPaths(.Library.site) ; if (!suppressWarnings(require(labelled, quietly = TRUE))) { install.packages('labelled', repos = 'https://cloud.r-project.org/') }"

chown -R ruck:ruck /var/lib/ruck/R
chmod -R 750 /var/lib/ruck/R
mkdir -p /var/log/ruck
if [ ! -L /var/lib/ruck/logs ] ; then
  if [ -d /var/lib/ruck/logs ] ; then
    mv /var/lib/ruck/logs/* /var/log/ruck/ 2>/dev/null || true
    rm -rf /var/lib/ruck/logs
  fi
  ln -s /var/log/ruck /var/lib/ruck/logs
fi
if [ ! -e /var/lib/ruck/conf ] ; then
  ln -s /etc/ruck /var/lib/ruck/conf
fi
exit 0