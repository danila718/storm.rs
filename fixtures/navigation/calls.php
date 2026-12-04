<?php

use Storm\Navigation\Mailer;
use Storm\Navigation\Logger;

$mailer = new Mailer();
$logger = new Logger();

/* 😀 */ $mailer->send('first');
$mailer->send('second');
$logger->send('log');
