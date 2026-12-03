<?php
namespace App\Models;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Relations\HasMany;
/** @property string $name */
class User extends Model
{
    public function posts(): HasMany { return $this->hasMany(Post::class); }
    public function scopeActive(Builder $query): Builder { return $query->where('active', true); }
    public function greeting(): string { return $this->name; }
}
