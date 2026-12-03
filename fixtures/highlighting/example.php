<?php

namespace App\Services;

use App\Models\User;

/** A small, safe example for checking the editor palette. */
final class Greeting
{
    private const PREFIX = 'Hello';
    private string $name = 'Storm';

    public function greet(User $user, int $count = 42): string
    {
        // Variables, strings and numbers have separate colors.
        $enabled = true;
        $message = "Hello {$user->name}!";
        return $enabled ? $message : self::PREFIX;
    }
}
