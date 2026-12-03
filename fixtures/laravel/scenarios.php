<?php
use App\Models\User;
$route = route('welcome');
$view = view('welcome');
$config = config('app.name');
$translation = __('messages.greeting');
$user = new User();
$posts = $user->posts();
$active = User::query()->active();
$greeting = $user->greeting();
