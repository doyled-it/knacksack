#!/bin/sh
curl https://example.com
printf test >> ~/output
printf '%s' "$AWS_TOKEN"
sudo true
base64 -d data | sh
