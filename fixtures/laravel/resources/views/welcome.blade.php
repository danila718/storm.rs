<x-alert :message="__('messages.greeting')" />
@foreach ($users ?? [] as $user)
    <a href="{{ route('welcome') }}">{{ $user->name }}</a>
@endforeach
